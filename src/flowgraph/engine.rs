//! VAC Flowgraph 評価エンジン（spec §5）。
//!
//! ## ハイブリッドモデル
//!
//! - **exec DAG**: eager strict。trigger（ingress / self-ingress / 明示発火）から始まり、
//!   `EffectfulNode` / `StatefulNode` / `PureNode`（flow 制御系）が順に発火する。
//! - **data DAG**: pull-demand lazy。副作用ノードが発火したとき、必要な data 入力を
//!   逆向きに評価し、結果はイベントの入力コンテキスト内で memoize。
//! - **Generation**: 外部/内部 trigger が発火するたびに `generation += 1`。
//!   Stateful の state は保持する。実行結果はイベントとともに配送し、
//!   後続イベントの更新で待機中イベントの値が置き換わることを防ぐ。

use crate::flowgraph::node::{
	ExecCtx, ExecFireSet, InputMap, NodeExecError, NodeImpl, PortDirection, PortSpec, PureEvalHost, StatefulCtx, TriggerEvent,
	TriggerHandle,
};
use crate::flowgraph::socket::{coerce_to_type, SocketType, SocketValue};
use crate::flowgraph::{FlowgraphStateModel, StateSnapshotFormat};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

pub type NodeId = String;
pub type PortName = String;

/// Topology only: no cached values, credentials, execution or state mutation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResolvedInputConnection {
	pub from_node: NodeId,
	pub from_port: PortName,
	pub to_port: PortName,
	pub exec: bool,
}

/// Execution outputs travel with their event; pure memoization is local to its evaluation.
#[derive(Default)]
struct EventContext {
	receipt: Option<std::sync::Arc<super::trigger_receipt::TriggerReceipt>>,
	values: std::sync::Arc<HashMap<PortRef, SocketValue>>,
	memo: HashMap<PortRef, SocketValue>,
}
impl EventContext {
	fn fork(&self) -> Self {
		Self {
			values: self.values.clone(),
			receipt: self.receipt.clone(),
			memo: HashMap::new(),
		}
	}
	fn publish(&mut self, node: &str, data: &InputMap) {
		let values = std::sync::Arc::make_mut(&mut self.values);
		values.retain(|port, _| port.node != node);
		for (port, value) in data {
			values.insert(PortRef::new(node, port), value.clone());
		}
		self.memo.clear();
	}
}
type ExecQueue = VecDeque<(NodeId, ExecFireSet, InputMap, EventContext)>;

/// 外部から `run_forever_with_bus` に渡す trigger bus を生成するヘルパ。
pub fn create_trigger_bus() -> (TriggerHandle, mpsc::UnboundedReceiver<TriggerEvent>) {
	let (tx, rx) = mpsc::unbounded_channel::<TriggerEvent>();
	(TriggerHandle::new(tx), rx)
}

pub fn create_program_command_bus() -> (ProgramCommandHandle, mpsc::UnboundedReceiver<ProgramCommand>) {
	let (tx, rx) = mpsc::unbounded_channel::<ProgramCommand>();
	(ProgramCommandHandle::new(tx), rx)
}

pub enum ProgramCommand {
	ExportStateSnapshot { respond_to: oneshot::Sender<ProgramStateSnapshot> },
}

#[derive(Clone)]
pub struct ProgramCommandHandle {
	sender: mpsc::UnboundedSender<ProgramCommand>,
}

impl std::fmt::Debug for ProgramCommandHandle {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ProgramCommandHandle").finish_non_exhaustive()
	}
}

impl ProgramCommandHandle {
	pub fn new(sender: mpsc::UnboundedSender<ProgramCommand>) -> Self {
		Self { sender }
	}

	pub async fn export_state_snapshot(&self) -> Result<ProgramStateSnapshot, ProgramCommandError> {
		let (respond_to, response) = oneshot::channel();
		self.sender
			.send(ProgramCommand::ExportStateSnapshot { respond_to })
			.map_err(|_| ProgramCommandError::ChannelClosed)?;
		response.await.map_err(|_| ProgramCommandError::ChannelClosed)
	}
}

#[derive(Debug, Error)]
pub enum ProgramCommandError {
	#[error("program command channel is closed")]
	ChannelClosed,
}

async fn recv_program_command(command_rx: &mut Option<mpsc::UnboundedReceiver<ProgramCommand>>) -> Option<ProgramCommand> {
	match command_rx {
		Some(rx) => rx.recv().await,
		None => std::future::pending().await,
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PortRef {
	pub node: NodeId,
	pub port: PortName,
}

impl PortRef {
	pub fn new(node: impl Into<NodeId>, port: impl Into<PortName>) -> Self {
		Self {
			node: node.into(),
			port: port.into(),
		}
	}
}

// ---------------------------------------------------------------------
// NodeInstance
// ---------------------------------------------------------------------

/// 1 ノードインスタンスの「身分」＋ 実行時キャッシュ。
pub struct NodeInstance {
	pub id: NodeId,
	pub impl_: NodeImpl,
	pub properties: InputMap,
	/// (generation, port_name) -> SocketValue のキャッシュ。Pure / Stateful の出力に使う。
	cache: HashMap<(u64, PortName), SocketValue>,
	/// 副作用ノード専用: 最後に exec 発火した generation と出力
	effectful_last_fired: Option<u64>,
	/// Stateful ノードの state version（state が書き換わるたびインクリメント）
	state_version: u64,
}

impl NodeInstance {
	fn new(id: NodeId, impl_: NodeImpl, properties: InputMap) -> Self {
		Self {
			id,
			impl_,
			properties,
			cache: HashMap::new(),
			effectful_last_fired: None,
			state_version: 0,
		}
	}
}

impl std::fmt::Debug for NodeInstance {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("NodeInstance")
			.field("id", &self.id)
			.field("impl_", &self.impl_)
			.field("properties", &self.properties)
			.field("state_version", &self.state_version)
			.finish()
	}
}

#[derive(Debug, Clone)]
pub struct Edge {
	pub from: PortRef,
	pub to: PortRef,
	pub is_exec: bool,
}

// ---------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------

#[derive(Default)]
pub struct FlowgraphBuilder {
	nodes: Vec<NodeInstance>,
	edges: Vec<Edge>,
}

impl FlowgraphBuilder {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn add_node(&mut self, id: impl Into<NodeId>, impl_: NodeImpl, properties: InputMap) -> &mut Self {
		let id = id.into();
		self.nodes.push(NodeInstance::new(id, impl_, properties));
		self
	}

	pub fn connect(&mut self, from: PortRef, to: PortRef) -> &mut Self {
		self.edges.push(Edge { from, to, is_exec: false });
		self
	}

	pub fn connect_exec(&mut self, from: PortRef, to: PortRef) -> &mut Self {
		self.edges.push(Edge { from, to, is_exec: true });
		self
	}

	pub fn build(self) -> Result<FlowgraphProgram, BuildError> {
		build_program(self.nodes, self.edges)
	}
}

// ---------------------------------------------------------------------
// 検証済みプログラム
// ---------------------------------------------------------------------

pub struct FlowgraphProgram {
	/// ランタイム観測（Runtime Mode 等）。未設定時はデフォルトの空ホスト。
	pub pure_host: PureEvalHost,
	nodes: HashMap<NodeId, NodeInstance>,
	/// データ入力ポート → 上流出力ポート（single-source）
	data_sources: HashMap<PortRef, PortRef>,
	/// データ入力ポート（multi=true のみ）→ 上流出力ポート集合
	data_sources_multi: HashMap<PortRef, Vec<PortRef>>,
	/// exec 出力ポート → 下流 exec 入力ポート集合
	exec_succ: HashMap<PortRef, Vec<PortRef>>,
	/// 入力ポートを一切持たないソースノード（初期 exec 発火候補）
	sources: Vec<NodeId>,
	/// 実行統計カウンタ（1-shot `execute()` 毎にリセット）
	generation_seed: u64,
}

impl FlowgraphProgram {
	/// Inspect the connections after loader alias/composition resolution. None is
	/// an unknown runtime node, whereas an empty list is a known unconnected node.
	/// These links alone do not prove event pairing or authorize a source rewrite.
	pub fn incoming_connections(&self, node: &str) -> Option<Vec<ResolvedInputConnection>> {
		if !self.nodes.contains_key(node) { return None; }
		let mut result = Vec::new();
		for (target, source) in &self.data_sources {
			if target.node == node {
				result.push(ResolvedInputConnection {from_node:source.node.clone(),from_port:source.port.clone(),to_port:target.port.clone(),exec:false});
			}
		}
		for (target, sources) in &self.data_sources_multi {
			if target.node == node {
				for source in sources {
					result.push(ResolvedInputConnection {from_node:source.node.clone(),from_port:source.port.clone(),to_port:target.port.clone(),exec:false});
				}
			}
		}
		for (source, targets) in &self.exec_succ {
			for target in targets {
				if target.node == node {
					result.push(ResolvedInputConnection {from_node:source.node.clone(),from_port:source.port.clone(),to_port:target.port.clone(),exec:true});
				}
			}
		}
		result.sort();
		Some(result)
	}

	pub fn node_ids(&self) -> impl Iterator<Item = &NodeId> {
		self.nodes.keys()
	}

	pub fn state_summary(&self) -> ProgramStateSummary {
		let mut nodes: Vec<ProgramStateNode> = self
			.nodes
			.iter()
			.filter_map(|(node_id, node)| {
				let NodeImpl::Stateful { .. } = &node.impl_ else {
					return None;
				};
				let spec = node.impl_.describe();
				let state_model = node.impl_.state_model();
				Some(ProgramStateNode {
					node: node_id.clone(),
					feature: spec.feature,
					version: node.state_version,
					state_model,
				})
			})
			.collect();
		nodes.sort_by(|a, b| a.node.cmp(&b.node));
		ProgramStateSummary {
			stateful_node_count: nodes.len(),
			snapshot_supported_node_count: nodes.iter().filter(|node| node.state_model.snapshot_supported).count(),
			restore_supported_node_count: nodes.iter().filter(|node| node.state_model.restore_supported).count(),
			nodes,
		}
	}

	pub fn export_state_snapshot(&self) -> ProgramStateSnapshot {
		let mut nodes: Vec<ProgramStateSnapshotNode> = self
			.nodes
			.iter()
			.filter_map(|(node_id, node)| {
				let NodeImpl::Stateful { .. } = &node.impl_ else {
					return None;
				};
				let state_model = node.impl_.state_model();
				if !state_model.snapshot_supported {
					return None;
				}
				let value = node.impl_.snapshot_state()?;
				let spec = node.impl_.describe();
				Some(ProgramStateSnapshotNode {
					node: node_id.clone(),
					feature: spec.feature,
					version: node.state_version,
					format: state_model.snapshot_format,
					value,
				})
			})
			.collect();
		nodes.sort_by(|a, b| a.node.cmp(&b.node));
		ProgramStateSnapshot {
			snapshot_node_count: nodes.len(),
			nodes,
		}
	}

	pub fn restore_state_snapshot(&mut self, snapshot: &ProgramStateSnapshot) -> Result<ProgramStateRestoreReport, StateRestoreError> {
		if snapshot.snapshot_node_count != snapshot.nodes.len() {
			return Err(StateRestoreError::SnapshotCountMismatch {
				declared: snapshot.snapshot_node_count,
				actual: snapshot.nodes.len(),
			});
		}
		let mut seen = HashSet::new();
		for item in &snapshot.nodes {
			if !seen.insert(item.node.clone()) {
				return Err(StateRestoreError::DuplicateNode { node: item.node.clone() });
			}
		}
		let mut nodes = Vec::new();
		for item in &snapshot.nodes {
			let node = self
				.nodes
				.get_mut(&item.node)
				.ok_or_else(|| StateRestoreError::UnknownNode { node: item.node.clone() })?;
			let spec = node.impl_.describe();
			if spec.feature != item.feature {
				return Err(StateRestoreError::FeatureMismatch {
					node: item.node.clone(),
					expected: spec.feature,
					actual: item.feature.clone(),
				});
			}
			let state_model = node.impl_.state_model();
			if !state_model.restore_supported {
				return Err(StateRestoreError::UnsupportedNode { node: item.node.clone() });
			}
			if state_model.snapshot_format != item.format {
				return Err(StateRestoreError::FormatMismatch {
					node: item.node.clone(),
					expected: state_model.snapshot_format,
					actual: item.format,
				});
			}
			node.impl_
				.restore_state(&item.value)
				.map_err(|detail| StateRestoreError::InvalidPayload {
					node: item.node.clone(),
					detail,
				})?;
			node.state_version = item.version;
			node.cache.clear();
			nodes.push(ProgramStateRestoreNode {
				node: item.node.clone(),
				feature: item.feature.clone(),
				version: item.version,
			});
		}
		Ok(ProgramStateRestoreReport {
			restored_node_count: nodes.len(),
			nodes,
		})
	}

	/// 1-shot 実行: 全ソースノードを初期発火して完走させる。event loop は `run_forever`。
	pub async fn execute(&mut self, ctx: &mut ExecCtx) -> Result<ProgramRun, NodeExecError> {
		let mut run = ProgramRun::default();
		self.generation_seed = self.generation_seed.wrapping_add(1);
		let generation = self.generation_seed;
		run.generation = generation;

		let mut queue: ExecQueue = VecDeque::new();
		for src in self.sources.clone() {
			queue.push_back((src, ExecFireSet::new(), InputMap::new(), EventContext::default()));
		}

		while let Some((node_id, fired, overrides, mut event)) = queue.pop_front() {
			self.fire_node(&node_id, fired, overrides, generation, ctx, &mut run, &mut queue, &mut event)
				.await?;
		}

		Ok(run)
	}

	/// 常駐 event loop: 初回 `execute` を 1 パス実行した後、trigger events を待って
	/// 対象ノードを発火し続ける。`shutdown` future が完了するまでブロックする。
	///
	/// 内部で trigger bus を自動生成する版。Delay 等「engine 内で完結する self-ingress」
	/// だけを扱うテスト向け。外部 Ingress と統合する場合は `run_forever_with_bus` を使う。
	pub async fn run_forever<F>(&mut self, ctx: &mut ExecCtx, shutdown: F) -> Result<ProgramRun, NodeExecError>
	where
		F: Future<Output = ()>,
	{
		let (handle, rx) = create_trigger_bus();
		self.run_forever_with_bus(ctx, handle, rx, shutdown, None).await
	}

	/// 外部生成した trigger bus を渡す版。Ingress ノードを外部（HTTP ハンドラ等）から
	/// 叩きたいとき、呼び出し側が `TriggerHandle` のクローンを保持しつつ receiver を
	/// engine に渡すというパターンで使う。
	pub async fn run_forever_with_bus<F>(
		&mut self,
		ctx: &mut ExecCtx,
		handle: TriggerHandle,
		rx: mpsc::UnboundedReceiver<TriggerEvent>,
		shutdown: F,
		trigger_gate: Option<std::sync::Arc<crate::flowgraph::activation::TriggerGate>>,
	) -> Result<ProgramRun, NodeExecError>
	where
		F: Future<Output = ()>,
	{
		self.run_forever_with_bus_and_commands(ctx, handle, rx, None, shutdown, trigger_gate)
			.await
	}

	pub async fn run_forever_with_bus_and_commands<F>(
		&mut self,
		ctx: &mut ExecCtx,
		handle: TriggerHandle,
		mut rx: mpsc::UnboundedReceiver<TriggerEvent>,
		mut command_rx: Option<mpsc::UnboundedReceiver<ProgramCommand>>,
		shutdown: F,
		trigger_gate: Option<std::sync::Arc<crate::flowgraph::activation::TriggerGate>>,
	) -> Result<ProgramRun, NodeExecError>
	where
		F: Future<Output = ()>,
	{
		ctx.trigger = Some(handle);
		ctx.trigger_gate = trigger_gate;

		// 初期化パス
		let mut run = self.execute(ctx).await?;

		tokio::pin!(shutdown);

		loop {
			tokio::select! {
			 biased;
			 _ = &mut shutdown => break,
			 event = rx.recv() => {
			  match event {
			   Some(event) => {
				self.handle_trigger(event, ctx, &mut run).await?;
			   }
			   None => break,
			  }
			 }
				 command = recv_program_command(&mut command_rx) => {
				  if let Some(command) = command {
				   self.handle_program_command(command);
				  }
				 }
			}
		}

		ctx.trigger = None;
		ctx.trigger_gate = None;
		Ok(run)
	}

	fn handle_program_command(&self, command: ProgramCommand) {
		match command {
			ProgramCommand::ExportStateSnapshot { respond_to } => {
				let _ = respond_to.send(self.export_state_snapshot());
			}
		}
	}

	/// 1 つの `TriggerEvent` を処理する。新しい generation を振り、対象ノードを発火。
	async fn handle_trigger(&mut self, event: TriggerEvent, ctx: &mut ExecCtx, run: &mut ProgramRun) -> Result<(), NodeExecError> {
		let receipt=event.receipt.clone();
		let cause_id = event.cause_id;
		let handle = ctx.trigger.take();
		ctx.trigger = handle.as_ref().map(|handle| handle.for_cause(cause_id));
		let outcome = vac_core::cause::scope(cause_id, self.handle_trigger_observed(event, ctx, run)).await;
		ctx.trigger = handle;
		if let Some(receipt)=receipt { receipt.finish(outcome.is_err()); }
		outcome
	}

	async fn handle_trigger_observed(&mut self, event: TriggerEvent, ctx: &mut ExecCtx, run: &mut ProgramRun) -> Result<(), NodeExecError> {
		if !self.nodes.contains_key(&event.node_id) {
			return Err(NodeExecError::Generic(anyhow::anyhow!(
				"TriggerEvent references unknown node '{}'",
				event.node_id
			)));
		}
		self.generation_seed = self.generation_seed.wrapping_add(1);
		let generation = self.generation_seed;
		if let Some(receipt)=&event.receipt { receipt.begin(generation); }

		let mut fired = ExecFireSet::new();
		for port in event.fired_exec {
			fired.insert(port);
		}

		let mut queue: ExecQueue = VecDeque::new();
		queue.push_back((event.node_id, fired, event.data_overrides, EventContext { receipt: event.receipt, ..Default::default() }));

		while let Some((node_id, fired, overrides, mut event)) = queue.pop_front() {
			if let Err(error) = self.fire_node(&node_id, fired, overrides, generation, ctx, run, &mut queue, &mut event).await {
				if let Some(receipt) = &event.receipt { receipt.step(&node_id, "failed", vec![]); }
				return Err(error);
			}
		}
		Ok(())
	}

	/// 1 ノードを「exec 発火」する。data 入力は pull で評価される。
	/// `data_overrides` は「この 1 回の発火に限って」pull より優先される値のマップ。
	/// `TriggerEvent::data_overrides` の伝搬に使う（Delay の self-trigger が典型例）。
	#[allow(clippy::too_many_arguments)]
	async fn fire_node(
		&mut self,
		node_id: &NodeId,
		fired_exec: ExecFireSet,
		data_overrides: InputMap,
		generation: u64,
		ctx: &mut ExecCtx,
		run: &mut ProgramRun,
		queue: &mut ExecQueue,
		event: &mut EventContext,
	) -> Result<(), NodeExecError> {
		if let Some(g) = ctx.trigger_gate.as_ref() {
			if !g.is_exec_active(node_id) {
				for port in &fired_exec {
					ctx.record_runtime_event(
						generation,
						node_id,
						port,
						crate::flowgraph::RuntimeTracePhase::ExecSuppressed,
						"exec",
						false,
					);
				}
				log::debug!("《Flowgraph》 exec 抑止 (RM-3 inactive): node={node_id}");
				if let Some(receipt) = &event.receipt { receipt.step(node_id, "suppressed", vec![]); }
				return Ok(());
			}
		}
		for port in &fired_exec {
			ctx.record_runtime_event(
				generation,
				node_id,
				port,
				crate::flowgraph::RuntimeTracePhase::ExecInput,
				"exec",
				true,
			);
		}

		let spec = self.nodes[node_id].impl_.describe();

		// data 入力を準備: overrides 優先、なければ pull
		let mut inputs: InputMap = HashMap::new();
		for port in spec.inputs.iter() {
			if port.is_exec {
				continue;
			}
			if !self.nodes[node_id].impl_.input_is_active(&port.name, &fired_exec)? {
				continue;
			}
			if let Some(v) = data_overrides.get(&port.name) {
				let coerced = coerce_input(node_id, &port.name, &port.ty, v.clone())?;
				inputs.insert(port.name.clone(), coerced);
				continue;
			}
			match self.pull_input(node_id, &port.name, generation, ctx, run, event).await? {
				Some(v) => {
					let coerced = coerce_input(node_id, &port.name, &port.ty, v)?;
					inputs.insert(port.name.clone(), coerced);
				}
				None => {
					if !port.optional && port.default.is_none() {
						return Err(NodeExecError::MissingRequiredInput(format!("{}:{}", node_id, port.name)));
					}
					if let Some(def) = port.default.as_ref() {
						let v = def
							.to_socket_value(&port.ty)
							.ok_or_else(|| NodeExecError::MissingRequiredInput(format!("{}:{}", node_id, port.name)))?;
						inputs.insert(port.name.clone(), v);
					}
				}
			}
		}

		// 評価: 種別ごとに分岐
		let trigger_handle_opt = ctx.trigger.clone();
		let prev_node_id = std::mem::replace(&mut ctx.node_id, node_id.clone());
		let node = self.nodes.get_mut(node_id).expect("node exists");
		let props = node.properties.clone();
		let result = match &mut node.impl_ {
			NodeImpl::Pure(pn) => pn.compute(&self.pure_host, &props, &inputs, &fired_exec).await?,
			NodeImpl::Stateful { node: sn, state } => {
				let sctx = StatefulCtx {
					node_id,
					trigger: trigger_handle_opt.as_ref(),
				};
				let before = node.state_version;
				let out = sn.compute_with_host(state.as_mut(), &props, &inputs, &fired_exec, &sctx, ctx).await?;
				node.state_version = before.wrapping_add(1);
				run.state_versions.insert(node_id.clone(), node.state_version);
				out
			}
			NodeImpl::Effectful(en) => {
				let result = en.execute(ctx, &props, &inputs, &fired_exec).await;
				if fired_exec.contains("exec_in") && spec.feature != "flowgraph.util.log" {
					ctx.record_effect_event(&spec.feature, result.as_ref().is_ok_and(|output| !output.fired_exec.contains("on_error")))
						.await;
				}
				result?
			}
		};
		ctx.node_id = prev_node_id;
		if let Some(receipt)=&event.receipt {
			receipt.step(node_id, "completed", result.fired_exec.iter().cloned().collect());
			for port in &result.fired_exec { receipt.observe(node_id,port); }
		}
		// Only an explicit Log node publishes its value. Ordinary data output
		// traces remain type-only. Bound text as well as the trace event count.
		if spec.feature == "flowgraph.util.log" && fired_exec.contains("exec_in") {
			let message = inputs.get("value").and_then(|value| value.as_str().ok()).unwrap_or("");
			let mut summary: String = message.chars().take(4096).collect();
			if message.chars().count() > 4096 {
				summary.push_str("… [truncated]");
			}
			ctx.record_runtime_event(
				generation,
				node_id,
				"value",
				crate::flowgraph::RuntimeTracePhase::Log,
				summary,
				true,
			);
		}

		// 統計
		run.exec_count.entry(node_id.clone()).and_modify(|n| *n += 1).or_insert(1);

		// 出力を cache
		event.publish(node_id, &result.data);
		let node = self.nodes.get_mut(node_id).unwrap();
		node.cache.clear();
		for (port, value) in result.data.iter() {
			node.cache.insert((generation, port.clone()), value.clone());
		}
		if node.impl_.is_effectful() {
			node.effectful_last_fired = Some(generation);
		}

		// 診断用: 全出力値を run に蓄積（memoize ではなく、テスト可視性のため）
		for (port, value) in result.data.iter() {
			run.stored_values.insert(PortRef::new(node_id, port), value.clone());
			ctx.record_runtime_event(
				generation,
				node_id,
				port,
				crate::flowgraph::RuntimeTracePhase::DataOutput,
				format!("type={}", value.type_of()),
				true,
			);
		}

		// exec 出力を下流に配送（下流は overrides なし）
		for fired_port in result.fired_exec.iter() {
			ctx.record_runtime_event(
				generation,
				node_id,
				fired_port,
				crate::flowgraph::RuntimeTracePhase::ExecOutput,
				"exec",
				true,
			);
			let src = PortRef::new(node_id, fired_port);
			if let Some(dst_list) = self.exec_succ.get(&src) {
				for dst in dst_list {
					let mut set = ExecFireSet::new();
					set.insert(dst.port.clone());
					queue.push_back((dst.node.clone(), set, InputMap::new(), event.fork()));
				}
			}
		}

		Ok(())
	}

	/// `(dst_node, dst_port)` の入力値を pull で評価。
	///
	/// - 上流ノードが Pure/Stateful: `pull_node_output()` で再帰評価し cache から返す
	/// - 上流ノードが Effectful: 発火済みで cache に値があれば返す、未発火ならエラー
	/// - 接続がなければ `None`（default / optional 判定は呼び出し側で行う）
	async fn pull_input(
		&mut self,
		dst_node: &NodeId,
		dst_port: &str,
		generation: u64,
		ctx: &mut ExecCtx,
		run: &mut ProgramRun,
		event: &mut EventContext,
	) -> Result<Option<SocketValue>, NodeExecError> {
		let pref = PortRef::new(dst_node, dst_port);
		// multi=true の場合（未実装、δ-2 以降で追加）
		if let Some(list) = self.data_sources_multi.get(&pref).cloned() {
			let mut out = Vec::with_capacity(list.len());
			for src in list {
				out.push(self.pull_node_output(&src.node, &src.port, generation, ctx, run, event).await?);
			}
			return Ok(Some(SocketValue::List(out)));
		}
		// single source
		if let Some(src) = self.data_sources.get(&pref).cloned() {
			return Ok(Some(
				self.pull_node_output(&src.node, &src.port, generation, ctx, run, event).await?,
			));
		}
		Ok(None)
	}

	/// 上流ノードの出力ポートの値を pull（demand lazy）。
	/// キャッシュがあれば即返す、なければ評価する。
	async fn pull_node_output(
		&mut self,
		src_node: &NodeId,
		src_port: &str,
		generation: u64,
		ctx: &mut ExecCtx,
		run: &mut ProgramRun,
		event: &mut EventContext,
	) -> Result<SocketValue, NodeExecError> {
		let key = PortRef::new(src_node, src_port);
		if let Some(value) = event.values.get(&key).or_else(|| event.memo.get(&key)) {
			run.cache_hits += 1;
			return Ok(value.clone());
		}
		// Input-free pure constants are safe to share across sibling events.
		let node = &self.nodes[src_node];
		if node.impl_.is_pure() && node.impl_.describe().inputs.is_empty() {
			if let Some(value) = node.cache.get(&(generation, src_port.to_string())) {
				run.cache_hits += 1;
				return Ok(value.clone());
			}
		}
		run.cache_misses += 1;
		if self.nodes[src_node].impl_.is_effectful() {
			let node = &self.nodes[src_node];
			let value = node
				.effectful_last_fired
				.and_then(|last| node.cache.get(&(last, src_port.to_string())))
				.cloned()
				.ok_or_else(|| NodeExecError::EffectfulPulledBeforeFiring(format!("{src_node}:{src_port}")))?;
			std::sync::Arc::make_mut(&mut event.values).insert(key, value.clone());
			return Ok(value);
		}
		self.evaluate_pure_or_stateful(src_node, generation, ctx, run, event).await?;
		event
			.values
			.get(&key)
			.or_else(|| event.memo.get(&key))
			.cloned()
			.ok_or_else(|| NodeExecError::MissingRequiredInput(format!("{src_node}:{src_port} (no output after compute)")))
	}

	/// Pure / Stateful ノードを pull コンテキストで評価。exec 発火は無効（data だけ取得）。
	async fn evaluate_pure_or_stateful(
		&mut self,
		node_id: &NodeId,
		generation: u64,
		ctx: &mut ExecCtx,
		run: &mut ProgramRun,
		event: &mut EventContext,
	) -> Result<(), NodeExecError> {
		let spec = self.nodes[node_id].impl_.describe();
		let mut inputs: InputMap = HashMap::new();
		for port in spec.inputs.iter() {
			if port.is_exec {
				continue;
			}
			match Box::pin(self.pull_input(node_id, &port.name, generation, ctx, run, event)).await? {
				Some(v) => {
					let coerced = coerce_input(node_id, &port.name, &port.ty, v)?;
					inputs.insert(port.name.clone(), coerced);
				}
				None => {
					if !port.optional && port.default.is_none() {
						return Err(NodeExecError::MissingRequiredInput(format!("{}:{}", node_id, port.name)));
					}
					if let Some(def) = port.default.as_ref() {
						let v = def
							.to_socket_value(&port.ty)
							.ok_or_else(|| NodeExecError::MissingRequiredInput(format!("{}:{}", node_id, port.name)))?;
						inputs.insert(port.name.clone(), v);
					}
				}
			}
		}

		let trigger_handle_opt = ctx.trigger.clone();
		let node = self.nodes.get_mut(node_id).unwrap();
		let props = node.properties.clone();
		// pull context では exec 発火 set は空（exec 発火は別経路）
		let empty_fired = ExecFireSet::new();
		let result = match &mut node.impl_ {
			NodeImpl::Pure(pn) => pn.compute(&self.pure_host, &props, &inputs, &empty_fired).await?,
			NodeImpl::Stateful { node: sn, state } => {
				let sctx = StatefulCtx {
					node_id,
					trigger: trigger_handle_opt.as_ref(),
				};
				let out = sn.compute_with_host(state.as_mut(), &props, &inputs, &empty_fired, &sctx, ctx).await?;
				node.state_version = node.state_version.wrapping_add(1);
				run.state_versions.insert(node_id.clone(), node.state_version);
				out
			}
			NodeImpl::Effectful(_) => unreachable!("effectful handled in pull_node_output"),
		};

		run.pure_evaluations.entry(node_id.clone()).and_modify(|n| *n += 1).or_insert(1);

		if self.nodes[node_id].impl_.is_stateful() {
			event.publish(node_id, &result.data);
		} else {
			for (port, value) in &result.data {
				event.memo.insert(PortRef::new(node_id, port), value.clone());
			}
		}
		// 全 data 出力を cache
		let node = self.nodes.get_mut(node_id).unwrap();
		node.cache.clear();
		for (port, value) in result.data.iter() {
			node.cache.insert((generation, port.clone()), value.clone());
		}
		for (port, value) in result.data.iter() {
			run.stored_values.insert(PortRef::new(node_id, port), value.clone());
		}
		Ok(())
	}
}

// ---------------------------------------------------------------------
// 実行結果
// ---------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct ProgramRun {
	pub generation: u64,
	/// 診断用: 評価された値のスナップショット
	pub stored_values: HashMap<PortRef, SocketValue>,
	/// ノード毎の exec 発火回数
	pub exec_count: HashMap<NodeId, usize>,
	/// Pure/Stateful の pull 評価回数（メモ化効果の可視化）
	pub pure_evaluations: HashMap<NodeId, usize>,
	/// Stateful ノードの観測済み state version（最後に評価された version）。
	pub state_versions: HashMap<NodeId, u64>,
	pub cache_hits: usize,
	pub cache_misses: usize,
}

impl ProgramRun {
	pub fn value_at(&self, node: &str, port: &str) -> Option<&SocketValue> {
		self.stored_values.get(&PortRef::new(node, port))
	}
	pub fn exec_count_of(&self, node: &str) -> usize {
		self.exec_count.get(node).copied().unwrap_or(0)
	}
	pub fn pure_evaluations_of(&self, node: &str) -> usize {
		self.pure_evaluations.get(node).copied().unwrap_or(0)
	}
	pub fn state_version_of(&self, node: &str) -> u64 {
		self.state_versions.get(node).copied().unwrap_or(0)
	}
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateSummary {
	pub stateful_node_count: usize,
	pub snapshot_supported_node_count: usize,
	pub restore_supported_node_count: usize,
	pub nodes: Vec<ProgramStateNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateNode {
	pub node: NodeId,
	pub feature: String,
	pub version: u64,
	pub state_model: FlowgraphStateModel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateSnapshot {
	pub snapshot_node_count: usize,
	pub nodes: Vec<ProgramStateSnapshotNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateSnapshotNode {
	pub node: NodeId,
	pub feature: String,
	pub version: u64,
	pub format: StateSnapshotFormat,
	pub value: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateRestoreReport {
	pub restored_node_count: usize,
	pub nodes: Vec<ProgramStateRestoreNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProgramStateRestoreNode {
	pub node: NodeId,
	pub feature: String,
	pub version: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum StateRestoreError {
	#[error("state snapshot node count mismatch: declared {declared}, actual {actual}")]
	SnapshotCountMismatch { declared: usize, actual: usize },
	#[error("state snapshot contains duplicate target node '{node}'")]
	DuplicateNode { node: NodeId },
	#[error("state restore target node '{node}' does not exist")]
	UnknownNode { node: NodeId },
	#[error("state restore target node '{node}' feature mismatch: expected '{expected}', snapshot has '{actual}'")]
	FeatureMismatch { node: NodeId, expected: String, actual: String },
	#[error("state restore target node '{node}' does not support restore")]
	UnsupportedNode { node: NodeId },
	#[error("state restore target node '{node}' format mismatch: expected '{expected:?}', snapshot has '{actual:?}'")]
	FormatMismatch {
		node: NodeId,
		expected: StateSnapshotFormat,
		actual: StateSnapshotFormat,
	},
	#[error("state restore target node '{node}' payload is invalid: {detail}")]
	InvalidPayload { node: NodeId, detail: String },
}

// ---------------------------------------------------------------------
// 構築時検証
// ---------------------------------------------------------------------

/// Phase λ: 両ポートが `string` のとき、閉集合メタが両方ある場合のみ upstream ⊆ downstream を要求する。
fn string_ports_closed_compatible(from_port: &PortSpec, to_port: &PortSpec) -> bool {
	if from_port.ty != SocketType::String || to_port.ty != SocketType::String {
		return true;
	}
	match (&from_port.closed_string_variants, &to_port.closed_string_variants) {
		(Some(from_set), Some(to_set)) => from_set.iter().all(|v| to_set.contains(v)),
		_ => true,
	}
}

fn build_program(raw_nodes: Vec<NodeInstance>, raw_edges: Vec<Edge>) -> Result<FlowgraphProgram, BuildError> {
	let mut nodes: HashMap<NodeId, NodeInstance> = HashMap::new();
	for n in raw_nodes {
		if nodes.contains_key(&n.id) {
			return Err(BuildError::DuplicateNodeId(n.id));
		}
		nodes.insert(n.id.clone(), n);
	}

	for e in &raw_edges {
		let from_node = nodes
			.get(&e.from.node)
			.ok_or_else(|| BuildError::UnknownNode(e.from.node.clone()))?;
		let to_node = nodes.get(&e.to.node).ok_or_else(|| BuildError::UnknownNode(e.to.node.clone()))?;
		let from_spec = from_node.impl_.describe();
		let to_spec = to_node.impl_.describe();
		let fp = from_spec
			.find_output(&e.from.port)
			.ok_or_else(|| BuildError::UnknownPort(e.from.clone()))?;
		let tp = to_spec
			.find_input(&e.to.port)
			.ok_or_else(|| BuildError::UnknownPort(e.to.clone()))?;
		if fp.direction != PortDirection::Output {
			return Err(BuildError::WrongDirection(e.from.clone()));
		}
		if tp.direction != PortDirection::Input {
			return Err(BuildError::WrongDirection(e.to.clone()));
		}
		if fp.is_exec != tp.is_exec {
			return Err(BuildError::ExecDataMixed(Box::new(ExecDataMixedDetail {
				from: e.from.clone(),
				to: e.to.clone(),
			})));
		}
		if !fp.ty.compatible_with(&tp.ty) {
			return Err(BuildError::TypeMismatch(Box::new(TypeMismatchDetail {
				from: e.from.clone(),
				from_ty: fp.ty.clone(),
				to: e.to.clone(),
				to_ty: tp.ty.clone(),
			})));
		}
		if !fp.is_exec && !string_ports_closed_compatible(fp, tp) {
			return Err(BuildError::StringClosedSetMismatch(Box::new(StringClosedSetMismatchDetail {
				from: e.from.clone(),
				to: e.to.clone(),
				upstream: fp.closed_string_variants.clone().unwrap_or_default(),
				downstream: tp.closed_string_variants.clone().unwrap_or_default(),
			})));
		}
	}

	let mut data_sources: HashMap<PortRef, PortRef> = HashMap::new();
	let mut data_sources_multi: HashMap<PortRef, Vec<PortRef>> = HashMap::new();
	let mut exec_succ: HashMap<PortRef, Vec<PortRef>> = HashMap::new();
	let mut data_fan_in: HashMap<PortRef, usize> = HashMap::new();

	for e in raw_edges {
		let from_node = nodes.get(&e.from.node).unwrap();
		let from_spec = from_node.impl_.describe();
		let fp = from_spec.find_output(&e.from.port).unwrap();
		if fp.ty == SocketType::Exec {
			exec_succ.entry(e.from.clone()).or_default().push(e.to.clone());
			continue;
		}
		// data
		let to_node = nodes.get(&e.to.node).unwrap();
		let to_spec = to_node.impl_.describe();
		let tp = to_spec.find_input(&e.to.port).unwrap();
		*data_fan_in.entry(e.to.clone()).or_insert(0) += 1;
		if !tp.multi && data_fan_in[&e.to] > 1 {
			return Err(BuildError::FanInOnNonMulti(e.to.clone()));
		}
		if tp.multi {
			data_sources_multi.entry(e.to.clone()).or_default().push(e.from.clone());
		} else {
			data_sources.insert(e.to.clone(), e.from.clone());
		}
	}

	detect_cycles_data(&nodes, &data_sources, &data_sources_multi)?;
	detect_cycles_exec(&nodes, &exec_succ)?;

	// ソース判定（spec §5.2）
	//
	// - Effectful / Stateful で inputs 空 → exec 発火の起点（外部 trigger なしでも初期発火）
	// - Pure で inputs 空 かつ outputs に exec を含む → exec ソース（Sequence 等）
	// - Pure で data のみ出力 → 初期発火しない（pull されて初めて評価、lazy）
	let mut sources: Vec<NodeId> = Vec::new();
	for (id, instance) in &nodes {
		let spec = instance.impl_.describe();
		// `flowgraph.util.timer_interval`: Stateful だが data 入力があり lazy では初回 arm されない。
		// `run_forever` の初回 `execute` で self-trigger を seed するため、exec 入力があっても source 集合に入れる。
		if spec.feature == "flowgraph.util.timer_interval" && matches!(&instance.impl_, NodeImpl::Stateful { .. }) {
			sources.push(id.clone());
			continue;
		}
		if !spec.inputs.is_empty() {
			continue;
		}
		let effectful_or_stateful = matches!(&instance.impl_, NodeImpl::Effectful(_) | NodeImpl::Stateful { .. });
		let pure_exec_source = instance.impl_.is_pure() && spec.outputs.iter().any(|p| p.is_exec);
		if effectful_or_stateful || pure_exec_source {
			sources.push(id.clone());
		}
	}
	sources.sort();

	Ok(FlowgraphProgram {
		pure_host: PureEvalHost::default(),
		nodes,
		data_sources,
		data_sources_multi,
		exec_succ,
		sources,
		generation_seed: 0,
	})
}

fn detect_cycles_data(
	nodes: &HashMap<NodeId, NodeInstance>,
	data_sources: &HashMap<PortRef, PortRef>,
	data_sources_multi: &HashMap<PortRef, Vec<PortRef>>,
) -> Result<(), BuildError> {
	let mut preds: HashMap<NodeId, HashSet<NodeId>> = HashMap::new();
	for (dst, src) in data_sources {
		preds.entry(dst.node.clone()).or_default().insert(src.node.clone());
	}
	for (dst, srcs) in data_sources_multi {
		for src in srcs {
			preds.entry(dst.node.clone()).or_default().insert(src.node.clone());
		}
	}
	dfs_detect_cycle(nodes, &preds, "data")
}

fn detect_cycles_exec(nodes: &HashMap<NodeId, NodeInstance>, exec_succ: &HashMap<PortRef, Vec<PortRef>>) -> Result<(), BuildError> {
	let mut preds: HashMap<NodeId, HashSet<NodeId>> = HashMap::new();
	for (src, dsts) in exec_succ {
		for dst in dsts {
			preds.entry(dst.node.clone()).or_default().insert(src.node.clone());
		}
	}
	dfs_detect_cycle(nodes, &preds, "exec")
}

fn dfs_detect_cycle(
	nodes: &HashMap<NodeId, NodeInstance>,
	preds: &HashMap<NodeId, HashSet<NodeId>>,
	kind: &'static str,
) -> Result<(), BuildError> {
	let mut visited: HashSet<NodeId> = HashSet::new();
	let mut stack: HashSet<NodeId> = HashSet::new();
	for id in nodes.keys() {
		if !visited.contains(id) && dfs_cycle(id, preds, &mut visited, &mut stack) {
			return Err(BuildError::CycleDetected(kind.into()));
		}
	}
	Ok(())
}

fn dfs_cycle(cur: &NodeId, preds: &HashMap<NodeId, HashSet<NodeId>>, visited: &mut HashSet<NodeId>, stack: &mut HashSet<NodeId>) -> bool {
	if stack.contains(cur) {
		return true;
	}
	if visited.contains(cur) {
		return false;
	}
	stack.insert(cur.clone());
	if let Some(pre) = preds.get(cur) {
		for p in pre {
			if dfs_cycle(p, preds, visited, stack) {
				return true;
			}
		}
	}
	stack.remove(cur);
	visited.insert(cur.clone());
	false
}

// ---------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum BuildError {
	#[error("ノード ID 重複: {0}")]
	DuplicateNodeId(NodeId),
	#[error("未登録ノードへの参照: {0}")]
	UnknownNode(NodeId),
	#[error("未知ポート: {0:?}")]
	UnknownPort(PortRef),
	#[error("ポート方向不整合: {0:?}")]
	WrongDirection(PortRef),
	#[error("エッジが exec と data を跨いでいる: {from:?} -> {to:?}", from = _0.from, to = _0.to)]
	ExecDataMixed(Box<ExecDataMixedDetail>),
	#[error("エッジの型不一致: {from:?}({from_ty}) -> {to:?}({to_ty})", from = _0.from, from_ty = _0.from_ty, to = _0.to, to_ty = _0.to_ty)]
	TypeMismatch(Box<TypeMismatchDetail>),
	#[error(
  "閉集合 string の包含関係不成立: {from:?} ({upstream:?}) -> {to:?} ({downstream:?})",
  from = _0.from,
  to = _0.to,
  upstream = _0.upstream,
  downstream = _0.downstream
 )]
	StringClosedSetMismatch(Box<StringClosedSetMismatchDetail>),
	#[error("single-input ポートに複数入力: {0:?}")]
	FanInOnNonMulti(PortRef),
	#[error("{0} DAG に循環を検出")]
	CycleDetected(String),
}

#[derive(Debug)]
pub struct TypeMismatchDetail {
	pub from: PortRef,
	pub from_ty: SocketType,
	pub to: PortRef,
	pub to_ty: SocketType,
}

#[derive(Debug)]
pub struct StringClosedSetMismatchDetail {
	pub from: PortRef,
	pub to: PortRef,
	pub upstream: Vec<String>,
	pub downstream: Vec<String>,
}

#[derive(Debug)]
pub struct ExecDataMixedDetail {
	pub from: PortRef,
	pub to: PortRef,
}

/// 入力値をポート型に合わせて暗黙 coerce（Float ↔ Quantity 等）。
///
/// Phase ξ-3 で追加。エッジ接続時の型互換は [`SocketType::compatible_with`] で許容
/// しているため、ランタイム配送の直前に値を target port 型へ揃える必要がある。
fn coerce_input(node_id: &NodeId, port_name: &str, target_ty: &SocketType, value: SocketValue) -> Result<SocketValue, NodeExecError> {
	coerce_to_type(value, target_ty)
		.map_err(|e| NodeExecError::Generic(anyhow::anyhow!("ノード '{}' の入力 '{}' の coerce 失敗: {}", node_id, port_name, e)))
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::*;
	use crate::flowgraph::node::{InputMap, NodeDescriptor, NodeOutput, NodeSpec, PortSpec, PureNode};
	use crate::flowgraph::nodes::flow::{BranchNode, SequenceNode};
	use crate::flowgraph::nodes::literal::{BoolLiteralNode, IntLiteralNode, StringLiteralNode};
	use crate::flowgraph::nodes::log::LogNode;
	use crate::flowgraph::nodes::state::IntCounterNode;
	use crate::flowgraph::socket::SocketValue;
	use async_trait::async_trait;
	use std::collections::VecDeque;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::Arc;

	fn assert_build_err<T, E: std::fmt::Debug>(r: Result<T, E>) -> E {
		match r {
			Ok(_) => panic!("expected Err"),
			Err(e) => e,
		}
	}

	#[test]
	fn incoming_connections_resolve_cross_file_speech_without_execution() {
		let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("flowgraph.example/chat-echo");
		let loaded=crate::flowgraph::load_flowgraph_dir(&root).unwrap();
		let before=loaded.program.export_state_snapshot();
		let connections=loaded.program.incoming_connections("tts::speaker").unwrap();
		assert_eq!(connections,vec![
			ResolvedInputConnection{from_node:"main::in".into(),from_port:"content".into(),to_port:"text".into(),exec:false},
			ResolvedInputConnection{from_node:"main::in".into(),from_port:"exec_out".into(),to_port:"exec_in".into(),exec:true},
			ResolvedInputConnection{from_node:"tts::engine_literal".into(),from_port:"value".into(),to_port:"engine".into(),exec:false},
		]);
		assert_eq!(loaded.program.incoming_connections("tts::engine_literal"),Some(vec![]));
		assert_eq!(loaded.program.incoming_connections("main::speaker"),None);
		assert_eq!(serde_json::to_value(before).unwrap(),serde_json::to_value(loaded.program.export_state_snapshot()).unwrap());
		let json=serde_json::to_string(&connections).unwrap();
		assert!(!json.contains("voicevox"),"Topology must not expose literal values");
	}

	#[tokio::test]
	async fn trigger_receipt_tracks_only_its_own_exec_chain() {
		use crate::flowgraph::trigger_receipt::{TriggerReceipt, ReceiptPhase};
		let mut builder=FlowgraphBuilder::new();
		builder.add_node("branch", NodeImpl::pure(Arc::new(BranchNode)), InputMap::new());
		let mut program=builder.build().unwrap();
		let mut ctx=ExecCtx::default();
		let mut run=ProgramRun::default();
		let watch=vec![("branch".into(),"then".into()),("branch".into(),"else".into())];
		let a=Arc::new(TriggerReceipt::new(watch.clone()).unwrap());
		let b=Arc::new(TriggerReceipt::new(watch.clone()).unwrap());
		for (receipt,condition) in [(a.clone(),true),(b.clone(),false)] {
			let mut event=TriggerEvent::new("branch").with_exec("exec_in").with_override("cond",SocketValue::Bool(condition));
			event.receipt=Some(receipt);
			program.handle_trigger(event,&mut ctx,&mut run).await.unwrap();
		}
		let first=a.snapshot().unwrap(); let second=b.snapshot().unwrap();
		assert_eq!(first.phase,ReceiptPhase::Finished);
		assert_eq!(first.outputs.into_iter().collect::<Vec<_>>(),vec![("branch".into(),"then".into())]);
		assert_eq!(second.outputs.into_iter().collect::<Vec<_>>(),vec![("branch".into(),"else".into())]);
		assert_ne!(first.generation,second.generation);
		assert_eq!(first.steps[0].outputs,vec!["then"]);
		assert_eq!(second.steps[0].outputs,vec!["else"]);
		assert_eq!(first.steps[0].status,"completed");
		let missing=Arc::new(TriggerReceipt::new(watch).unwrap());
		let mut event=TriggerEvent::new("missing");event.receipt=Some(missing.clone());
		assert!(program.handle_trigger(event,&mut ctx,&mut run).await.is_err());
		assert_eq!(missing.snapshot().unwrap().phase,ReceiptPhase::Failed);
	}

	#[tokio::test]
	async fn twitch_trial_receipt_follows_real_notice_chain_and_suppression() {
		use crate::flowgraph::{nodes::{ingress::TwitchEventsubIngressNode, twitch_notice::TwitchNoticeNode}, trigger_receipt::{TriggerReceipt, ReceiptPhase}};
		let mut builder=FlowgraphBuilder::new();
		builder.add_node("events",NodeImpl::pure(Arc::new(TwitchEventsubIngressNode)),InputMap::new());
		builder.add_node("notice",NodeImpl::stateful(Arc::new(TwitchNoticeNode)),InputMap::new());
		builder.add_node("output",NodeImpl::effectful(Arc::new(LogNode)),InputMap::new());
		builder.connect_exec(PortRef::new("events","exec_out"),PortRef::new("notice","exec_in"));
		for port in ["event_type","payload","meta"] { builder.connect(PortRef::new("events",port),PortRef::new("notice",port)); }
		builder.connect_exec(PortRef::new("notice","on_notice"),PortRef::new("output","exec_in"));
		builder.connect(PortRef::new("notice","content"),PortRef::new("output","value"));
		let mut program=builder.build().unwrap();
		let gate=crate::flowgraph::activation::TriggerGate::all_exec_active();
		let mut ctx=ExecCtx { trigger_gate:Some(gate.clone()), ..Default::default() };
		let mut run=ProgramRun::default();
		for (kind,payload) in [
			("channel.raid",serde_json::json!({"from_broadcaster_user_name":"Guest","from_broadcaster_user_login":"guest","to_broadcaster_user_id":"123","viewers":12})),
			("channel.follow",serde_json::json!({"user_name":"Guest","user_login":"guest","broadcaster_user_id":"123"})),
			("channel.channel_points_custom_reward_redemption.add",serde_json::json!({"id":"trial-reward","user_name":"Guest","broadcaster_user_id":"123","reward":{"title":"ズーム"}})),
		] {
			let receipt=Arc::new(TriggerReceipt::new(vec![("events".into(),"exec_out".into())]).unwrap());
			let mut event=TriggerEvent::new("events").with_exec("__trigger__")
				.with_override("__event_type__",SocketValue::String(kind.into()))
				.with_override("__payload__",SocketValue::Json(payload))
				.with_override("__meta__",SocketValue::Json(serde_json::json!({"message_id":kind,"simulated":true})));
			event.receipt=Some(receipt.clone());
			program.handle_trigger(event,&mut ctx,&mut run).await.unwrap();
			let result=receipt.snapshot().unwrap();
			assert_eq!(result.phase,ReceiptPhase::Finished);
			assert_eq!(result.steps.iter().map(|s|s.node.as_str()).collect::<Vec<_>>(),vec!["events","notice","output"]);
			assert!(result.steps[1].outputs.contains(&"on_notice".into()));
		}
		gate.set_global_exec_suppress(true);
		let receipt=Arc::new(TriggerReceipt::new(vec![("events".into(),"exec_out".into())]).unwrap());
		let mut event=TriggerEvent::new("events").with_exec("__trigger__");event.receipt=Some(receipt.clone());
		program.handle_trigger(event,&mut ctx,&mut run).await.unwrap();
		assert_eq!(receipt.snapshot().unwrap().steps[0].status,"suppressed");
		assert!(receipt.snapshot().unwrap().outputs.is_empty());
	}

	/// Acceptance gate for event-value preservation before adding event merging.
	#[tokio::test]
	async fn successive_exec_events_keep_their_own_state_value() {
		use crate::flowgraph::nodes::convert::IntToStringNode;
		let mut builder = FlowgraphBuilder::new();
		builder.add_node("start", NodeImpl::pure(Arc::new(SequenceNode::new(2))), InputMap::new());
		builder.add_node("counter", NodeImpl::stateful(Arc::new(IntCounterNode)), InputMap::new());
		builder.add_node("text", NodeImpl::pure(Arc::new(IntToStringNode)), InputMap::new());
		builder.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		builder.connect(PortRef::new("start", "exec_1"), PortRef::new("counter", "increment"));
		builder.connect(PortRef::new("start", "exec_2"), PortRef::new("counter", "increment"));
		builder.connect(PortRef::new("counter", "value"), PortRef::new("text", "value"));
		builder.connect(PortRef::new("text", "result"), PortRef::new("log", "value"));
		builder.connect(PortRef::new("counter", "changed"), PortRef::new("log", "exec_in"));
		let mut program = builder.build().unwrap();
		let mut ctx = ExecCtx::default();
		for generation in 0..32 {
			ctx.trace.clear();
			program.execute(&mut ctx).await.unwrap();
			assert_eq!(
				ctx.trace,
				[format!("log: {}", generation * 2 + 1), format!("log: {}", generation * 2 + 2)],
				"each changed event must retain its own value"
			);
			for node in program.nodes.values() {
				assert!(
					node.cache
						.keys()
						.all(|(cached_generation, _)| *cached_generation == program.generation_seed),
					"old generations must not accumulate"
				);
			}
		}
	}

	/// 遅延ノードを挟んで再び起動した先でも、元の出来事の番号が残る。番号のない実行には付かない。
	#[tokio::test]
	async fn cause_survives_a_delayed_retrigger() {
		use crate::flowgraph::nodes::delay::DelayNode;
		struct Probe(Arc<std::sync::Mutex<Vec<Option<u64>>>>);
		impl crate::flowgraph::node::NodeDescriptor for Probe {
			fn describe(&self) -> crate::flowgraph::node::NodeSpec {
				let mut spec = LogNode.describe();
				spec.inputs.retain(|port| port.is_exec);
				spec
			}
		}
		#[async_trait::async_trait]
		impl crate::flowgraph::node::EffectfulNode for Probe {
			async fn execute(
				&self,
				_: &mut ExecCtx,
				_: &InputMap,
				_: &InputMap,
				_: &ExecFireSet,
			) -> Result<crate::flowgraph::node::NodeOutput, NodeExecError> {
				self.0.lock().unwrap().push(vac_core::cause::current());
				Ok(crate::flowgraph::node::NodeOutput::new())
			}
		}
		let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
		let mut builder = FlowgraphBuilder::new();
		builder.add_node("delay", NodeImpl::stateful(Arc::new(DelayNode)), InputMap::new());
		builder.add_node("probe", NodeImpl::effectful(Arc::new(Probe(seen.clone()))), InputMap::new());
		builder.connect_exec(PortRef::new("delay", "exec_out"), PortRef::new("probe", "exec_in"));
		let mut program = builder.build().unwrap();
		let (handle, rx) = create_trigger_bus();
		for cause in [Some(41), None, Some(42)] {
			let event = TriggerEvent::new("delay")
				.with_exec("exec_in")
				.with_cause(cause)
				.with_override("value", SocketValue::Json(serde_json::json!("x")))
				.with_override("delay_ms", SocketValue::Int(1));
			handle.send(event).unwrap();
		}
		program
			.run_forever_with_bus(
				&mut ExecCtx::default(),
				handle,
				rx,
				tokio::time::sleep(std::time::Duration::from_millis(300)),
				None,
			)
			.await
			.unwrap();
		let mut seen = seen.lock().unwrap().clone();
		seen.sort();
		// 起動時の初期実行(None)は、上流のないノードにだけ走るため probe には来ない。
		assert_eq!(seen, [None, Some(41), Some(42)]);
	}

	#[tokio::test]
	async fn runtime_trace_records_instance_provenance_and_phases() {
		let mut builder = FlowgraphBuilder::new();
		builder.add_node("main/@speaker::log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		builder.add_node(
			"private-data",
			NodeImpl::pure(Arc::new(StringLiteralNode)),
			[("value".into(), SocketValue::String("unlogged secret".into()))]
				.into_iter()
				.collect(),
		);
		let mut program = builder.build().unwrap();
		let (handle, rx) = create_trigger_bus();
		let external = handle.clone();
		let trace = Arc::new(std::sync::RwLock::new(VecDeque::new()));
		let mut ctx = ExecCtx {
			runtime_trace: Some(trace.clone()),
			runtime_provenance: HashMap::from([("main/@speaker".into(), ("tts/module".into(), "speaker".into()))]),
			..Default::default()
		};
		let sender = tokio::spawn(async move {
			let _ = external.send(TriggerEvent::new("private-data"));
			let _ = external.send(
				TriggerEvent::new("main/@speaker::log")
					.with_exec("exec_in")
					.with_override("value", SocketValue::String("secret payload".into())),
			);
		});
		program
			.run_forever_with_bus(&mut ctx, handle, rx, tokio::time::sleep(std::time::Duration::from_millis(30)), None)
			.await
			.unwrap();
		sender.await.unwrap();
		let events = trace.read().unwrap();
		assert!(events.iter().any(|event| {
			event.runtime_node_id == "main/@speaker::log"
				&& event.source_fq == "tts/module"
				&& event.instance_path == "speaker"
				&& event.phase == crate::flowgraph::RuntimeTracePhase::ExecInput
				&& event.active
		}));
		use crate::flowgraph::RuntimeTracePhase;
		assert!(events
			.iter()
			.any(|event| event.runtime_node_id == "private-data" && event.phase == RuntimeTracePhase::DataOutput));
		assert!(events.iter().all(|event| !event.value_summary.contains("unlogged secret")));
		let explicit_logs: Vec<_> = events.iter().filter(|event| event.phase == RuntimeTracePhase::Log).collect();
		assert_eq!(explicit_logs.len(), 1);
		assert_eq!(explicit_logs[0].value_summary, "secret payload");
		assert!(events
			.iter()
			.filter(|event| event.phase != RuntimeTracePhase::Log)
			.all(|event| !event.value_summary.contains("secret payload")));
	}

	// ----- 構築時検証テスト -------------------------------------------------

	#[test]
	fn build_detects_duplicate_id() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("n", NodeImpl::pure(Arc::new(StringLiteralNode)), InputMap::new());
		b.add_node("n", NodeImpl::pure(Arc::new(StringLiteralNode)), InputMap::new());
		let e = assert_build_err(b.build());
		assert!(matches!(e, BuildError::DuplicateNodeId(_)), "{e:?}");
	}

	#[test]
	fn build_detects_unknown_node_ref() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("a", NodeImpl::pure(Arc::new(StringLiteralNode)), InputMap::new());
		b.connect(PortRef::new("a", "value"), PortRef::new("missing", "value"));
		let e = assert_build_err(b.build());
		assert!(matches!(e, BuildError::UnknownNode(_)), "{e:?}");
	}

	#[test]
	fn build_detects_unknown_port() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("a", NodeImpl::pure(Arc::new(StringLiteralNode)), InputMap::new());
		b.add_node("b", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.connect(PortRef::new("a", "no_such_port"), PortRef::new("b", "value"));
		let e = assert_build_err(b.build());
		assert!(matches!(e, BuildError::UnknownPort(_)), "{e:?}");
	}

	#[test]
	fn build_detects_type_mismatch() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("i", NodeImpl::pure(Arc::new(IntLiteralNode)), InputMap::new());
		b.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.connect(PortRef::new("i", "value"), PortRef::new("log", "value"));
		let e = assert_build_err(b.build());
		assert!(matches!(e, BuildError::TypeMismatch(_)), "{e:?}");
	}

	#[test]
	fn build_detects_exec_data_mixed() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		// 通常エッジに exec 出力を繋ぐ → exec/data 混合
		b.connect(PortRef::new("seq", "exec_1"), PortRef::new("log", "value"));
		let e = assert_build_err(b.build());
		assert!(matches!(e, BuildError::TypeMismatch(_) | BuildError::ExecDataMixed(_)), "{e:?}");
	}

	// ----- 基本実行テスト ---------------------------------------------------

	#[tokio::test]
	async fn sequence_fires_log_in_order() {
		// Sequence(3) → Log ×3
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(3))), InputMap::new());
		for i in 1..=3 {
			let id = format!("log{i}");
			b.add_node(&id, NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
			b.add_node(
				&format!("msg{i}"),
				NodeImpl::pure(Arc::new(StringLiteralNode)),
				[("value".into(), SocketValue::String(format!("#{i}")))].into_iter().collect(),
			);
			b.connect_exec(PortRef::new("seq", format!("exec_{i}")), PortRef::new(&id, "exec_in"));
			b.connect(PortRef::new(&format!("msg{i}"), "value"), PortRef::new(&id, "value"));
		}
		let mut prog = b.build().expect("build");
		let mut ctx = ExecCtx::default();
		let _run = prog.execute(&mut ctx).await.expect("execute");
		assert_eq!(ctx.trace.len(), 3);
		assert!(ctx.trace[0].contains("#1"));
		assert!(ctx.trace[1].contains("#2"));
		assert!(ctx.trace[2].contains("#3"));
	}

	/// Phase \u{3be}-4: Quantity 出力を String ポート（LogNode.value）へ繋ぐと、
	/// engine レベルの暗黙 coerce が `"{value} {unit}"` に自動変換して trace に流す。
	#[tokio::test]
	async fn log_receives_quantity_as_formatted_string() {
		use crate::flowgraph::nodes::literal::FloatLiteralNode;
		use crate::flowgraph::nodes::unit::UnitAssignNode;
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.add_node(
			"speed",
			NodeImpl::pure(Arc::new(FloatLiteralNode)),
			[("value".into(), SocketValue::Float(9.81))].into_iter().collect(),
		);
		b.add_node(
			"assign",
			NodeImpl::pure(Arc::new(UnitAssignNode)),
			[("unit".into(), SocketValue::String("m/s^2".into()))].into_iter().collect(),
		);
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("log", "exec_in"));
		b.connect(PortRef::new("speed", "value"), PortRef::new("assign", "value"));
		b.connect(PortRef::new("assign", "result"), PortRef::new("log", "value"));
		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let _run = prog.execute(&mut ctx).await.unwrap();
		assert_eq!(ctx.trace.len(), 1, "exactly one log line");
		let line = &ctx.trace[0];
		assert!(line.contains("9.81"), "value present: {line}");
		assert!(
			line.contains("m") && line.contains("s"),
			"unit (m/s^2 canonical form) present: {line}"
		);
	}

	#[tokio::test]
	async fn string_literal_pulls_lazily_for_log() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.add_node(
			"msg",
			NodeImpl::pure(Arc::new(StringLiteralNode)),
			[("value".into(), SocketValue::String("lazy-hi".into()))].into_iter().collect(),
		);
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("log", "exec_in"));
		b.connect(PortRef::new("msg", "value"), PortRef::new("log", "value"));
		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let run = prog.execute(&mut ctx).await.unwrap();
		assert!(ctx.trace[0].contains("lazy-hi"));
		assert_eq!(run.pure_evaluations_of("msg"), 1);
		assert_eq!(run.pure_evaluations_of("seq"), 0, "source は exec 発火、pull 評価でない");
	}

	#[tokio::test]
	async fn stateful_exec_updates_state_version_observation() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node("counter", NodeImpl::stateful(Arc::new(IntCounterNode)), InputMap::new());
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("counter", "increment"));

		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let run = prog.execute(&mut ctx).await.unwrap();

		assert_eq!(run.state_version_of("counter"), 1);
		assert_eq!(run.value_at("counter", "value"), Some(&SocketValue::Int(1)));
	}

	#[tokio::test]
	async fn program_state_summary_reports_current_versions() {
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node("counter", NodeImpl::stateful(Arc::new(IntCounterNode)), InputMap::new());
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("counter", "increment"));

		let mut prog = b.build().unwrap();
		let before = prog.state_summary();
		assert_eq!(before.stateful_node_count, 1);
		assert_eq!(before.snapshot_supported_node_count, 1);
		assert_eq!(before.restore_supported_node_count, 1);
		assert_eq!(before.nodes[0].node, "counter");
		assert_eq!(before.nodes[0].feature, "flowgraph.state.int_counter");
		assert_eq!(before.nodes[0].version, 0);
		assert!(before.nodes[0].state_model.snapshot_supported);
		assert_eq!(
			before.nodes[0].state_model.snapshot_format,
			crate::flowgraph::StateSnapshotFormat::Json
		);
		assert!(before.nodes[0].state_model.restore_supported);
		let initial_snapshot = prog.export_state_snapshot();
		assert_eq!(initial_snapshot.snapshot_node_count, 1);
		assert_eq!(initial_snapshot.nodes[0].value, serde_json::json!({ "value": 0 }));

		let mut ctx = ExecCtx::default();
		let _run = prog.execute(&mut ctx).await.unwrap();
		let after = prog.state_summary();
		assert_eq!(after.nodes[0].version, 1);
		let snapshot = prog.export_state_snapshot();
		assert_eq!(snapshot.nodes[0].node, "counter");
		assert_eq!(snapshot.nodes[0].feature, "flowgraph.state.int_counter");
		assert_eq!(snapshot.nodes[0].version, 1);
		assert_eq!(snapshot.nodes[0].format, crate::flowgraph::StateSnapshotFormat::Json);
		assert_eq!(snapshot.nodes[0].value, serde_json::json!({ "value": 1 }));

		let mut restored_builder = FlowgraphBuilder::new();
		restored_builder.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		restored_builder.add_node("counter", NodeImpl::stateful(Arc::new(IntCounterNode)), InputMap::new());
		restored_builder.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("counter", "increment"));
		let mut restored = restored_builder.build().unwrap();
		let restore_report = restored.restore_state_snapshot(&snapshot).unwrap();
		assert_eq!(restore_report.restored_node_count, 1);
		assert_eq!(restore_report.nodes[0].node, "counter");
		let restored_summary = restored.state_summary();
		assert_eq!(restored_summary.nodes[0].version, 1);
		assert_eq!(restored.export_state_snapshot().nodes[0].value, serde_json::json!({ "value": 1 }));

		let _run = restored.execute(&mut ExecCtx::default()).await.unwrap();
		let restored_after = restored.export_state_snapshot();
		assert_eq!(restored_after.nodes[0].version, 2);
		assert_eq!(restored_after.nodes[0].value, serde_json::json!({ "value": 2 }));

		let mut count_mismatch = snapshot.clone();
		count_mismatch.snapshot_node_count = 2;
		assert_eq!(
			restored.restore_state_snapshot(&count_mismatch).unwrap_err(),
			StateRestoreError::SnapshotCountMismatch { declared: 2, actual: 1 }
		);

		let mut duplicate = snapshot.clone();
		duplicate.nodes.push(snapshot.nodes[0].clone());
		duplicate.snapshot_node_count = duplicate.nodes.len();
		assert_eq!(
			restored.restore_state_snapshot(&duplicate).unwrap_err(),
			StateRestoreError::DuplicateNode { node: "counter".into() }
		);
	}

	// ----- Branch の dead-port elimination ---------------------------------

	/// 評価回数を数える計測用 pure ノード（String を渡すだけ）。
	struct CountingString(Arc<AtomicUsize>, String);
	impl NodeDescriptor for CountingString {
		fn describe(&self) -> NodeSpec {
			NodeSpec {
				feature: "test.counting_string".into(),
				title: "CountingString".into(),
				category: "test".into(),
				description: None,
				inputs: vec![],
				outputs: vec![PortSpec::output("value", "Value", SocketType::String)],
				properties: vec![],
			}
		}
	}
	#[async_trait]
	impl PureNode for CountingString {
		async fn compute(
			&self,
			_host: &crate::flowgraph::node::PureEvalHost,
			_p: &InputMap,
			_i: &InputMap,
			_f: &ExecFireSet,
		) -> Result<NodeOutput, NodeExecError> {
			self.0.fetch_add(1, Ordering::SeqCst);
			Ok(NodeOutput::new().set_data("value", SocketValue::String(self.1.clone())))
		}
	}

	#[tokio::test]
	async fn branch_does_not_evaluate_dead_then_branch() {
		// Seq -> Branch(cond=false) -> then: Log(counter_then) / else: Log(counter_else)
		let then_count = Arc::new(AtomicUsize::new(0));
		let else_count = Arc::new(AtomicUsize::new(0));

		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node(
			"cond",
			NodeImpl::pure(Arc::new(BoolLiteralNode)),
			[("value".into(), SocketValue::Bool(false))].into_iter().collect(),
		);
		b.add_node("branch", NodeImpl::pure(Arc::new(BranchNode)), InputMap::new());
		b.add_node("log_then", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.add_node("log_else", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.add_node(
			"msg_then",
			NodeImpl::pure(Arc::new(CountingString(then_count.clone(), "then-side".into()))),
			InputMap::new(),
		);
		b.add_node(
			"msg_else",
			NodeImpl::pure(Arc::new(CountingString(else_count.clone(), "else-side".into()))),
			InputMap::new(),
		);
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("branch", "exec_in"));
		b.connect(PortRef::new("cond", "value"), PortRef::new("branch", "cond"));
		b.connect_exec(PortRef::new("branch", "then"), PortRef::new("log_then", "exec_in"));
		b.connect_exec(PortRef::new("branch", "else"), PortRef::new("log_else", "exec_in"));
		b.connect(PortRef::new("msg_then", "value"), PortRef::new("log_then", "value"));
		b.connect(PortRef::new("msg_else", "value"), PortRef::new("log_else", "value"));

		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let _ = prog.execute(&mut ctx).await.unwrap();

		// else 側のみ実行された
		assert_eq!(ctx.trace.len(), 1);
		assert!(ctx.trace[0].contains("else-side"));
		// 死んだ then 側の msg_then は pull されない → 評価回数 0
		assert_eq!(then_count.load(Ordering::SeqCst), 0, "dead port が評価されている");
		assert_eq!(else_count.load(Ordering::SeqCst), 1);
	}

	// ----- メモ化テスト ----------------------------------------------------

	#[tokio::test]
	async fn pure_node_memoized_within_one_generation() {
		// 1 つの pure ノードを 2 つの Log が共有
		let count = Arc::new(AtomicUsize::new(0));
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(2))), InputMap::new());
		b.add_node(
			"msg",
			NodeImpl::pure(Arc::new(CountingString(count.clone(), "shared".into()))),
			InputMap::new(),
		);
		b.add_node("log1", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.add_node("log2", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("log1", "exec_in"));
		b.connect_exec(PortRef::new("seq", "exec_2"), PortRef::new("log2", "exec_in"));
		b.connect(PortRef::new("msg", "value"), PortRef::new("log1", "value"));
		b.connect(PortRef::new("msg", "value"), PortRef::new("log2", "value"));

		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let run = prog.execute(&mut ctx).await.unwrap();
		assert_eq!(ctx.trace.len(), 2);
		// 2 回 pull されたが評価は 1 回
		assert_eq!(count.load(Ordering::SeqCst), 1);
		assert_eq!(run.pure_evaluations_of("msg"), 1);
		assert!(run.cache_hits >= 1);
	}

	#[tokio::test]
	async fn generation_separates_caches() {
		// 同じ program を 2 回 execute して、各 generation で再評価されることを確認
		let count = Arc::new(AtomicUsize::new(0));
		let mut b = FlowgraphBuilder::new();
		b.add_node("seq", NodeImpl::pure(Arc::new(SequenceNode::new(1))), InputMap::new());
		b.add_node(
			"msg",
			NodeImpl::pure(Arc::new(CountingString(count.clone(), "gen".into()))),
			InputMap::new(),
		);
		b.add_node("log", NodeImpl::effectful(Arc::new(LogNode)), InputMap::new());
		b.connect_exec(PortRef::new("seq", "exec_1"), PortRef::new("log", "exec_in"));
		b.connect(PortRef::new("msg", "value"), PortRef::new("log", "value"));

		let mut prog = b.build().unwrap();
		let mut ctx = ExecCtx::default();
		let r1 = prog.execute(&mut ctx).await.unwrap();
		let r2 = prog.execute(&mut ctx).await.unwrap();
		assert_ne!(r1.generation, r2.generation);
		// 2 回の generation で計 2 回評価
		assert_eq!(count.load(Ordering::SeqCst), 2);
	}
}
