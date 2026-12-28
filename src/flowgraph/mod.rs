//! VAC Flowgraph ランタイム（Phase δ）。
//!
//! 仕様は `docs/roadmap/phase-delta-spec.md` 参照。δ-1 v2 はハイブリッド骨格:
//! - [`socket`]: `SocketType` / `SocketValue`
//! - [`node`]: `NodeSpec` + `PureNode` / `StatefulNode` / `EffectfulNode` trait + `NodeImpl` enum
//! - [`engine`]: `FlowgraphBuilder` / `FlowgraphProgram` + pull-demand lazy + generation
//! - [`nodes`]: Literal / Log / Branch / Sequence（動作確認用）
//! - [`registry`] (δ-5): 組込みノードカタログ（feature → `NodeSpec` / `NodeImpl`）。
//! - [`loader`] (δ-5): `*.flowgraph.toml` ファイル群のパース + fq name 解決 +
//!   `FlowgraphProgram` 構築。単一ファイル / ディレクトリ両対応。
//! - [`runtime`] (δ-6): ロード結果を `State` から共有するためのハンドル（`FlowgraphRuntime`）。

pub mod activation;
#[cfg(test)]
mod asset_portability_tests;
#[cfg(test)]
mod dictionary_command_tests;
pub mod config;
pub mod docs;
pub mod document;
pub mod engine;
pub mod trigger_receipt;
pub mod fixture_runner;
pub mod fragment;
pub mod loader;
pub mod node;
pub mod nodes;
pub mod osc;
pub mod package_lock_file;
pub mod quantity;
pub mod registry;
pub mod runtime;
pub mod socket;
pub mod speech_routes;
pub mod speech_route_sources;
pub mod source_transaction;
pub mod spawn;
pub mod state_model;
pub mod state_snapshot_file;
pub mod table;
pub mod tts;
pub mod vmc;
pub mod vrchat;

pub use activation::{
	build_node_exec_active_map, file_effective_exec_active, file_fq_for_node_id, mode_group_orphan_diagnostics, TriggerGate,
};
pub use config::{parse_offset_str, ConfigError as FlowgraphConfigError, FlowgraphInstanceConfig};
pub use engine::{
	BuildError, Edge, FlowgraphBuilder, FlowgraphProgram, NodeId, NodeInstance, PortName, PortRef, ProgramCommandError,
	ProgramCommandHandle, ProgramRun, ProgramStateNode, ProgramStateRestoreNode, ProgramStateRestoreReport, ProgramStateSnapshot,
	ProgramStateSnapshotNode, ProgramStateSummary, StateRestoreError,
};
pub use loader::{
	file_activation_meta, load_file, load_flowgraph_dir, Diagnostic, DiagnosticCode, FlowgraphFileActivationMeta, GraphSignature,
	GraphSignatureFile, GraphSignaturePort, GraphSignatureTrigger, LoadError, LoadReport, LoadedNodeMeta, Severity,
};
pub use node::{
	EffectfulNode, ExecCtx, ExecFireSet, InputMap, NodeDescriptor, NodeExecError, NodeImpl, NodeOutput, NodeSpec, OutputMap, PortDirection,
	PortSpec, PropertySpec, PureEvalHost, PureNode, RuntimeTraceBuffer, RuntimeTraceEvent, RuntimeTracePhase, SocketValueRepr,
	StatefulNode,
};
pub use package_lock_file::{
	read_package_lock_file, write_package_lock_file, PackageLockFile, PackageLockFileError, FLOWGRAPH_PACKAGE_LOCK_FILE_KIND,
	FLOWGRAPH_PACKAGE_LOCK_FILE_NAME, FLOWGRAPH_PACKAGE_LOCK_FILE_SCHEMA_VERSION,
};
pub use registry::{default_registry, registry, NodeRegistry};
pub use runtime::{shared_flowgraph_new, FlowgraphRuntime, RuntimeHandle, SharedFlowgraph};
pub use socket::{SocketType, SocketTypeExpr, SocketTypeExprKind, SocketValue, TypeParseError, ValueCastError};
pub use state_model::{
	FlowgraphStateModel, StateLifetime, StateMigrationPolicy, StatePersistencePolicy, StateRestorePolicy, StateScope, StateSnapshotFormat,
	StateSnapshotPolicy, StateStorage,
};
pub use state_snapshot_file::{
	profile_local_state_snapshot_dir_name, profile_local_state_snapshot_path, read_state_snapshot_file, write_state_snapshot_file,
	ProgramStateSnapshotFile, StateSnapshotFileError, FLOWGRAPH_STATE_SNAPSHOT_DIR, FLOWGRAPH_STATE_SNAPSHOT_FILE_KIND,
	FLOWGRAPH_STATE_SNAPSHOT_FILE_NAME, FLOWGRAPH_STATE_SNAPSHOT_FILE_SCHEMA_VERSION,
};
pub use table::{ColumnSpec, Row, Table, TableFromJsonError, TableSchema};

pub(crate) mod write_lock;
