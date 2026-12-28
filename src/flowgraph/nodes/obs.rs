//! OBS WebSocket v5 連携ノード。
//!
//! Phase σ の first slice。OBS 側で WebSocket Server を有効化している前提で、
//! `ws://127.0.0.1:4455` へ短命接続し、1 request を送って閉じる。

use crate::flowgraph::node::{
	get_optional_bool, get_optional_int, get_optional_string, get_required_json, get_required_string, EffectfulNode, ExecCtx, ExecFireSet,
	InputMap, NodeDescriptor, NodeExecError, NodeOutput, NodeSpec, PortSpec,
};
use crate::flowgraph::socket::{FlowResult, SocketType, SocketValue};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
struct ObsRequest {
	url: String,
	password: String,
	request_type: String,
	request_data: JsonValue,
	timeout_ms: i64,
}

#[derive(Debug, Clone)]
struct ObsResponse {
	status_code: i64,
	response_data: JsonValue,
}

pub struct ObsRequestNode;

impl NodeDescriptor for ObsRequestNode {
	fn describe(&self) -> NodeSpec {
		NodeSpec {
			feature: "flowgraph.obs.request".into(),
			title: "OBS: Request".into(),
			category: "obs".into(),
			description: Some("OBS WebSocket v5 に 1 request を送る汎用ノード。OBS 側で WebSocket Server を有効化しておく。".into()),
			inputs: vec![
				PortSpec::exec_input("exec_in", "Exec"),
				PortSpec::input("url", "URL", SocketType::String).with_default(SocketValue::String("ws://127.0.0.1:4455".into())),
				PortSpec::input("password", "Password", SocketType::String).with_default(SocketValue::String(String::new())),
				PortSpec::input("request_type", "Request Type", SocketType::String),
				PortSpec::input("request_data", "Request Data", SocketType::Json)
					.with_default(SocketValue::Json(JsonValue::Object(Default::default()))),
				PortSpec::input("timeout_ms", "Timeout ms", SocketType::Int).with_default(SocketValue::Int(3000)),
			],
			outputs: vec![
				PortSpec::exec_output("exec_out", "On Success"),
				PortSpec::exec_output("on_error", "On Error"),
				PortSpec::output("ok", "OK", SocketType::Bool),
				PortSpec::output("status_code", "Status Code", SocketType::Int),
				PortSpec::output("response", "Response", SocketType::Json),
				PortSpec::output("error", "Error", SocketType::String),
				PortSpec::output("result", "Result", SocketType::Result(Box::new(SocketType::Json))),
			],
			properties: vec![],
		}
	}
}

#[async_trait]
impl EffectfulNode for ObsRequestNode {
	async fn execute(
		&self,
		ctx: &mut ExecCtx,
		_props: &InputMap,
		inputs: &InputMap,
		fired_exec: &ExecFireSet,
	) -> Result<NodeOutput, NodeExecError> {
		if !fired_exec.contains("exec_in") {
			return Ok(NodeOutput::new());
		}
		let req = ObsRequest {
			url: get_optional_string(inputs, "url", "ws://127.0.0.1:4455")?,
			password: get_optional_string(inputs, "password", "")?,
			request_type: get_required_string(inputs, "request_type")?,
			request_data: get_required_json(inputs, "request_data")?.clone(),
			timeout_ms: get_optional_int(inputs, "timeout_ms", 3000)?,
		};
		execute_obs_request_node(ctx, req).await
	}
}

pub struct ObsSetCurrentProgramSceneNode;
pub struct ObsGetCurrentProgramSceneNode;
pub struct ObsSetSceneItemEnabledNode;
pub struct ObsGetSourceScreenshotNode;
pub struct ObsStartRecordNode;
pub struct ObsStopRecordNode;
pub struct ObsStartStreamNode;
pub struct ObsStopStreamNode;
pub struct ObsTriggerStudioModeTransitionNode;

impl NodeDescriptor for ObsSetCurrentProgramSceneNode {
	fn describe(&self) -> NodeSpec {
		NodeSpec {
			feature: "flowgraph.obs.set_current_program_scene".into(),
			title: "OBS: Set Current Program Scene".into(),
			category: "obs".into(),
			description: Some("OBS WebSocket v5 の `SetCurrentProgramScene` を呼び、現在の番組シーンを切り替える。".into()),
			inputs: vec![
				PortSpec::exec_input("exec_in", "Exec"),
				PortSpec::input("url", "URL", SocketType::String).with_default(SocketValue::String("ws://127.0.0.1:4455".into())),
				PortSpec::input("password", "Password", SocketType::String).with_default(SocketValue::String(String::new())),
				PortSpec::input("scene_name", "Scene Name", SocketType::String),
				PortSpec::input("timeout_ms", "Timeout ms", SocketType::Int).with_default(SocketValue::Int(3000)),
			],
			outputs: obs_common_outputs(),
			properties: vec![],
		}
	}
}

#[async_trait]
impl EffectfulNode for ObsSetCurrentProgramSceneNode {
	async fn execute(
		&self,
		ctx: &mut ExecCtx,
		_props: &InputMap,
		inputs: &InputMap,
		fired_exec: &ExecFireSet,
	) -> Result<NodeOutput, NodeExecError> {
		if !fired_exec.contains("exec_in") {
			return Ok(NodeOutput::new());
		}
		let scene_name = get_required_string(inputs, "scene_name")?;
		let req = ObsRequest {
			url: get_optional_string(inputs, "url", "ws://127.0.0.1:4455")?,
			password: get_optional_string(inputs, "password", "")?,
			request_type: "SetCurrentProgramScene".into(),
			request_data: json!({ "sceneName": scene_name }),
			timeout_ms: get_optional_int(inputs, "timeout_ms", 3000)?,
		};
		execute_obs_request_node(ctx, req).await
	}
}

impl NodeDescriptor for ObsGetCurrentProgramSceneNode {
	fn describe(&self) -> NodeSpec {
		NodeSpec {
			feature: "flowgraph.obs.get_current_program_scene".into(),
			title: "OBS: Get Current Program Scene".into(),
			category: "obs".into(),
			description: Some("OBS WebSocket v5 の `GetCurrentProgramScene` を呼び、現在の番組シーン名を返す。".into()),
			inputs: obs_connection_inputs(),
			outputs: {
				let mut outputs = obs_common_outputs();
				outputs.push(PortSpec::output("scene_name", "Scene Name", SocketType::String));
				outputs
			},
			properties: vec![],
		}
	}
}

#[async_trait]
impl EffectfulNode for ObsGetCurrentProgramSceneNode {
	async fn execute(
		&self,
		ctx: &mut ExecCtx,
		_props: &InputMap,
		inputs: &InputMap,
		fired_exec: &ExecFireSet,
	) -> Result<NodeOutput, NodeExecError> {
		if !fired_exec.contains("exec_in") {
			return Ok(NodeOutput::new());
		}
		let req = obs_request_from_inputs(inputs, "GetCurrentProgramScene", JsonValue::Object(Default::default()))?;
		match call_obs_with_timeout(req.clone()).await {
			Ok(resp) => {
				let scene_name = resp
					.response_data
					.get("currentProgramSceneName")
					.and_then(JsonValue::as_str)
					.unwrap_or("")
					.to_string();
				ctx.log(format!("obs.get_current_program_scene: {scene_name}"));
				Ok(common_success_output(resp).set_data("scene_name", SocketValue::String(scene_name)))
			}
			Err(e) => {
				ctx.log(format!("obs.get_current_program_scene error: {e}"));
				Ok(common_error_output(e).set_data("scene_name", SocketValue::String(String::new())))
			}
		}
	}
}

impl NodeDescriptor for ObsSetSceneItemEnabledNode {
	fn describe(&self) -> NodeSpec {
		NodeSpec {
			feature: "flowgraph.obs.set_scene_item_enabled".into(),
			title: "OBS: Set Scene Item Enabled".into(),
			category: "obs".into(),
			description: Some(
				"OBS WebSocket v5 の `SetSceneItemEnabled` を呼び、scene item の表示/非表示を切り替える。`scene_item_id` が負なら `source_name` から ID を解決する。".into(),
			),
			inputs: {
				let mut inputs = obs_connection_inputs();
				inputs.push(PortSpec::input("scene_name", "Scene Name", SocketType::String));
				inputs.push(
					PortSpec::input("source_name", "Source Name", SocketType::String)
						.with_default(SocketValue::String(String::new())),
				);
				inputs.push(PortSpec::input("scene_item_id", "Scene Item ID", SocketType::Int).with_default(SocketValue::Int(-1)));
				inputs.push(PortSpec::input("enabled", "Enabled", SocketType::Bool).with_default(SocketValue::Bool(true)));
				inputs
			},
			outputs: {
				let mut outputs = obs_common_outputs();
				outputs.push(PortSpec::output("scene_item_id", "Scene Item ID", SocketType::Int));
				outputs
			},
			properties: vec![],
		}
	}
}

#[async_trait]
impl EffectfulNode for ObsSetSceneItemEnabledNode {
	async fn execute(
		&self,
		ctx: &mut ExecCtx,
		_props: &InputMap,
		inputs: &InputMap,
		fired_exec: &ExecFireSet,
	) -> Result<NodeOutput, NodeExecError> {
		if !fired_exec.contains("exec_in") {
			return Ok(NodeOutput::new());
		}
		let scene_name = get_required_string(inputs, "scene_name")?;
		let enabled = get_optional_bool(inputs, "enabled", true)?;
		let timeout_ms = get_optional_int(inputs, "timeout_ms", 3000)?;
		let url = get_optional_string(inputs, "url", "ws://127.0.0.1:4455")?;
		let password = get_optional_string(inputs, "password", "")?;
		let mut scene_item_id = get_optional_int(inputs, "scene_item_id", -1)?;
		if scene_item_id < 0 {
			let source_name = get_optional_string(inputs, "source_name", "")?;
			if source_name.trim().is_empty() {
				return Err(NodeExecError::Generic(anyhow::anyhow!(
					"source_name is required when scene_item_id is negative"
				)));
			}
			let get_id_req = ObsRequest {
				url: url.clone(),
				password: password.clone(),
				request_type: "GetSceneItemId".into(),
				request_data: json!({ "sceneName": scene_name, "sourceName": source_name }),
				timeout_ms,
			};
			match call_obs_with_timeout(get_id_req).await {
				Ok(resp) => {
					scene_item_id = resp
						.response_data
						.get("sceneItemId")
						.and_then(JsonValue::as_i64)
						.ok_or_else(|| NodeExecError::Generic(anyhow::anyhow!("OBS response missing sceneItemId")))?;
				}
				Err(e) => {
					ctx.log(format!("obs.set_scene_item_enabled resolve error: {e}"));
					return Ok(common_error_output(e).set_data("scene_item_id", SocketValue::Int(-1)));
				}
			}
		}
		let req = ObsRequest {
			url,
			password,
			request_type: "SetSceneItemEnabled".into(),
			request_data: json!({
				"sceneName": scene_name,
				"sceneItemId": scene_item_id,
				"sceneItemEnabled": enabled,
			}),
			timeout_ms,
		};
		match call_obs_with_timeout(req.clone()).await {
			Ok(resp) => {
				ctx.log(format!(
					"obs.set_scene_item_enabled: scene_item_id={scene_item_id} enabled={enabled}"
				));
				Ok(common_success_output(resp).set_data("scene_item_id", SocketValue::Int(scene_item_id)))
			}
			Err(e) => {
				ctx.log(format!("obs.set_scene_item_enabled error: {e}"));
				Ok(common_error_output(e).set_data("scene_item_id", SocketValue::Int(scene_item_id)))
			}
		}
	}
}

impl NodeDescriptor for ObsGetSourceScreenshotNode {
	fn describe(&self) -> NodeSpec {
		let mut inputs = obs_connection_inputs();
		inputs.extend([
			PortSpec::input("scene_name", "Scene Name", SocketType::String),
			PortSpec::input("source_name", "Source Name", SocketType::String),
			PortSpec::input("image_format", "Image Format", SocketType::String).with_default(SocketValue::String("png".into())),
			PortSpec::input("width", "Width", SocketType::Int).with_default(SocketValue::Int(1280)),
			PortSpec::input("height", "Height", SocketType::Int).with_default(SocketValue::Int(720)),
		]);
		let mut outputs = obs_common_outputs();
		outputs.push(PortSpec::output("image_data_url", "Image Data URL", SocketType::String));
		outputs.push(PortSpec::output("capture_metadata", "Source / capture time", SocketType::Json));
		NodeSpec {
			feature: "flowgraph.obs.get_source_screenshot".into(),
			title: "OBS: Get Explicit Source Screenshot".into(),
			category: "obs".into(),
			description: Some(
				"明示したscene/sourceの所属を確認してから静止画を取得する。Program出力やデスクトップ全体は推定しない。".into(),
			),
			inputs,
			outputs,
			properties: vec![],
		}
	}
}

#[async_trait]
impl EffectfulNode for ObsGetSourceScreenshotNode {
	async fn execute(
		&self,
		ctx: &mut ExecCtx,
		_props: &InputMap,
		inputs: &InputMap,
		fired_exec: &ExecFireSet,
	) -> Result<NodeOutput, NodeExecError> {
		if !fired_exec.contains("exec_in") {
			return Ok(NodeOutput::new());
		}
		let url = get_optional_string(inputs, "url", "ws://127.0.0.1:4455")?;
		let password = get_optional_string(inputs, "password", "")?;
		let scene_name = get_optional_string(inputs, "scene_name", "")?;
		let source_name = get_optional_string(inputs, "source_name", "")?;
		let image_format = get_optional_string(inputs, "image_format", "png")?;
		let width = get_optional_int(inputs, "width", 1280)?;
		let height = get_optional_int(inputs, "height", 720)?;
		let timeout_ms = get_optional_int(inputs, "timeout_ms", 3000)?;
		match get_source_screenshot(&url, &password, &scene_name, &source_name, &image_format, width, height, timeout_ms).await {
			Ok(screenshot) => {
				ctx.log(format!("obs.get_source_screenshot: scene={scene_name} source={source_name} ok"));
				Ok(common_success_output(ObsResponse {
					status_code: 100,
					response_data: json!({
						"sceneName": scene_name,
						"sourceName": source_name,
						"imageData": screenshot.image_data_url,
					}),
				})
				.set_data("capture_metadata", SocketValue::Json(json!({"scene_name":scene_name,"source_name":source_name,"request_started_at":screenshot.request_started_at,"response_received_at":screenshot.response_received_at,"request_elapsed_ms":screenshot.request_elapsed_ms})))
				.set_data("image_data_url", SocketValue::String(screenshot.image_data_url)))
			}
			Err(error) => Ok(common_error_output(error).set_data("image_data_url", SocketValue::String(String::new()))),
		}
	}
}

macro_rules! obs_simple_request_node {
	($name:ident, $feature:literal, $title:literal, $description:literal, $request_type:literal) => {
		impl NodeDescriptor for $name {
			fn describe(&self) -> NodeSpec {
				NodeSpec {
					feature: $feature.into(),
					title: $title.into(),
					category: "obs".into(),
					description: Some($description.into()),
					inputs: obs_connection_inputs(),
					outputs: obs_common_outputs(),
					properties: vec![],
				}
			}
		}

		#[async_trait]
		impl EffectfulNode for $name {
			async fn execute(
				&self,
				ctx: &mut ExecCtx,
				_props: &InputMap,
				inputs: &InputMap,
				fired_exec: &ExecFireSet,
			) -> Result<NodeOutput, NodeExecError> {
				if !fired_exec.contains("exec_in") {
					return Ok(NodeOutput::new());
				}
				let req = obs_request_from_inputs(inputs, $request_type, JsonValue::Object(Default::default()))?;
				execute_obs_request_node(ctx, req).await
			}
		}
	};
}

obs_simple_request_node!(
	ObsStartRecordNode,
	"flowgraph.obs.start_record",
	"OBS: Start Record",
	"OBS WebSocket v5 の `StartRecord` を呼び、録画を開始する。",
	"StartRecord"
);
obs_simple_request_node!(
	ObsStopRecordNode,
	"flowgraph.obs.stop_record",
	"OBS: Stop Record",
	"OBS WebSocket v5 の `StopRecord` を呼び、録画を停止する。",
	"StopRecord"
);
obs_simple_request_node!(
	ObsStartStreamNode,
	"flowgraph.obs.start_stream",
	"OBS: Start Stream",
	"OBS WebSocket v5 の `StartStream` を呼び、配信を開始する。",
	"StartStream"
);
obs_simple_request_node!(
	ObsStopStreamNode,
	"flowgraph.obs.stop_stream",
	"OBS: Stop Stream",
	"OBS WebSocket v5 の `StopStream` を呼び、配信を停止する。",
	"StopStream"
);
obs_simple_request_node!(
	ObsTriggerStudioModeTransitionNode,
	"flowgraph.obs.trigger_studio_mode_transition",
	"OBS: Trigger Studio Mode Transition",
	"OBS WebSocket v5 の `TriggerStudioModeTransition` を呼び、Studio Mode の transition を実行する。",
	"TriggerStudioModeTransition"
);

fn obs_connection_inputs() -> Vec<PortSpec> {
	vec![
		PortSpec::exec_input("exec_in", "Exec"),
		PortSpec::input("url", "URL", SocketType::String).with_default(SocketValue::String("ws://127.0.0.1:4455".into())),
		PortSpec::input("password", "Password", SocketType::String).with_default(SocketValue::String(String::new())),
		PortSpec::input("timeout_ms", "Timeout ms", SocketType::Int).with_default(SocketValue::Int(3000)),
	]
}

fn obs_request_from_inputs(inputs: &InputMap, request_type: &str, request_data: JsonValue) -> Result<ObsRequest, NodeExecError> {
	Ok(ObsRequest {
		url: get_optional_string(inputs, "url", "ws://127.0.0.1:4455")?,
		password: get_optional_string(inputs, "password", "")?,
		request_type: request_type.into(),
		request_data,
		timeout_ms: get_optional_int(inputs, "timeout_ms", 3000)?,
	})
}

fn obs_common_outputs() -> Vec<PortSpec> {
	vec![
		PortSpec::exec_output("exec_out", "On Success"),
		PortSpec::exec_output("on_error", "On Error"),
		PortSpec::output("ok", "OK", SocketType::Bool),
		PortSpec::output("status_code", "Status Code", SocketType::Int),
		PortSpec::output("response", "Response", SocketType::Json),
		PortSpec::output("error", "Error", SocketType::String),
		PortSpec::output("result", "Result", SocketType::Result(Box::new(SocketType::Json))),
	]
}

async fn execute_obs_request_node(ctx: &mut ExecCtx, req: ObsRequest) -> Result<NodeOutput, NodeExecError> {
	match call_obs_with_timeout(req.clone()).await {
		Ok(resp) => {
			ctx.log(format!("obs.request: {} ok status={}", req.request_type, resp.status_code));
			Ok(common_success_output(resp))
		}
		Err(e) => {
			ctx.log(format!("obs.request: {} error: {e}", req.request_type));
			Ok(common_error_output(e))
		}
	}
}

fn common_success_output(resp: ObsResponse) -> NodeOutput {
	NodeOutput::new()
		.set_data("ok", SocketValue::Bool(true))
		.set_data("status_code", SocketValue::Int(resp.status_code))
		.set_data("response", SocketValue::Json(resp.response_data.clone()))
		.set_data("error", SocketValue::String(String::new()))
		.set_data("result", SocketValue::Result(FlowResult::ok(SocketValue::Json(resp.response_data))))
		.fire_exec("exec_out")
}

fn common_error_output(e: impl Into<String>) -> NodeOutput {
	let e = e.into();
	NodeOutput::new()
		.set_data("ok", SocketValue::Bool(false))
		.set_data("status_code", SocketValue::Int(0))
		.set_data("response", SocketValue::Json(JsonValue::Null))
		.set_data("error", SocketValue::String(e.clone()))
		.set_data("result", SocketValue::Result(FlowResult::err(e).with_code("obs.request")))
		.fire_exec("on_error")
}

async fn call_obs_with_timeout(req: ObsRequest) -> Result<ObsResponse, String> {
	let timeout_ms = req.timeout_ms.clamp(100, 60_000) as u64;
	tokio::time::timeout(Duration::from_millis(timeout_ms), call_obs(req))
		.await
		.map_err(|_| format!("timeout after {timeout_ms}ms"))?
}

/// OBS へ1つ頼み、返事の中身を受け取る。
pub(crate) async fn ask(url: &str, password: &str, request_type: &str, request_data: JsonValue) -> Result<JsonValue, String> {
	let req = ObsRequest { url: url.into(), password: password.into(), request_type: request_type.into(), request_data, timeout_ms: 3000 };
	call_obs_with_timeout(req).await.map(|response| response.response_data)
}

#[derive(Debug, Clone)]
pub(crate) struct ObsSourceScreenshot {
	pub image_data_url: String,
	pub request_started_at: String,
	pub response_received_at: String,
	pub request_elapsed_ms: u64,
}

/// scene/sourceを双方明示させ、scene item所属確認後にだけGetSourceScreenshotを実行する。
pub(crate) async fn get_source_screenshot(
	url: &str,
	password: &str,
	scene_name: &str,
	source_name: &str,
	image_format: &str,
	width: i64,
	height: i64,
	timeout_ms: i64,
) -> Result<ObsSourceScreenshot, String> {
	let scene_name = scene_name.trim();
	let source_name = source_name.trim();
	if scene_name.is_empty() || source_name.is_empty() {
		return Err("scene_name and source_name must both be explicitly specified".into());
	}
	let format = image_format.trim().to_ascii_lowercase();
	if !matches!(format.as_str(), "png" | "jpg" | "jpeg") {
		return Err("image_format must be png, jpg, or jpeg".into());
	}
	if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
		return Err("width and height must be in 1..=4096".into());
	}
	let membership = ObsRequest {
		url: url.to_string(),
		password: password.to_string(),
		request_type: "GetSceneItemId".into(),
		request_data: json!({"sceneName": scene_name, "sourceName": source_name}),
		timeout_ms,
	};
	call_obs_with_timeout(membership)
		.await
		.map_err(|error| format!("source is not a member of the explicitly selected scene: {error}"))?;
	// Bounds of our screenshot request, not OBS's pixel acquisition timestamp.
	let request_started_at = jiff::Timestamp::now().to_string();
	let request_clock = std::time::Instant::now();
	let response = call_obs_with_timeout(ObsRequest {
		url: url.to_string(),
		password: password.to_string(),
		request_type: "GetSourceScreenshot".into(),
		request_data: json!({
			"sourceName": source_name,
			"imageFormat": format,
			"imageWidth": width,
			"imageHeight": height,
		}),
		timeout_ms,
	})
	.await?;
	let response_received_at = jiff::Timestamp::now().to_string();
	let request_elapsed_ms = u64::try_from(request_clock.elapsed().as_millis()).unwrap_or(u64::MAX);
	let image_data_url = response
		.response_data
		.get("imageData")
		.and_then(JsonValue::as_str)
		.filter(|value| value.starts_with("data:image/"))
		.ok_or_else(|| "OBS response did not contain imageData data URL".to_string())?
		.to_string();
	Ok(ObsSourceScreenshot { image_data_url, request_started_at, response_received_at, request_elapsed_ms })
}

type ObsSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// つないで名乗る。`events` は、受け取りたい知らせの種類。
async fn open_obs(url: &str, password: &str, events: Option<u32>) -> Result<ObsSocket, String> {
	let (mut ws, _) = tokio_tungstenite::connect_async(url.trim())
		.await
		.map_err(|e| format!("connect failed: {e}"))?;

	let hello = next_json_message(&mut ws).await?;
	let auth = match hello.get("d").and_then(|d| d.get("authentication")) {
		Some(auth) => make_auth(password)(auth)?,
		None => None,
	};
	let mut identify = json!({
		"op": 1,
		"d": {
			"rpcVersion": 1
		}
	});
	if let Some(auth) = auth {
		identify["d"]["authentication"] = JsonValue::String(auth);
	}
	if let Some(events) = events {
		identify["d"]["eventSubscriptions"] = events.into();
	}
	send_json_message(&mut ws, &identify).await?;
	wait_for_op(&mut ws, 2).await?;
	Ok(ws)
}

/// 配信と録画の、いまの様子と変化を受け取り続ける。つなげなければ `false`、つないだ後に切れたら `true`。
pub(crate) async fn follow_outputs(url: &str, password: &str, mut heard: impl FnMut(&JsonValue)) -> bool {
	/// `EventSubscription::Outputs`
	const OUTPUTS: u32 = 1 << 6;
	let Ok(Ok(mut ws)) = tokio::time::timeout(Duration::from_secs(5), open_obs(url, password, Some(OUTPUTS))).await else {
		return false;
	};
	for what in ["GetStreamStatus", "GetRecordStatus"] {
		let request = json!({"op": 6, "d": {"requestType": what, "requestId": what}});
		if send_json_message(&mut ws, &request).await.is_err() {
			return true;
		}
	}
	while let Ok(message) = next_json_message(&mut ws).await {
		if matches!(message["op"].as_i64(), Some(5 | 7)) {
			heard(&message["d"]);
		}
	}
	true
}

async fn call_obs(req: ObsRequest) -> Result<ObsResponse, String> {
	if req.request_type.trim().is_empty() {
		return Err("request_type is empty".into());
	}
	let mut ws = open_obs(&req.url, &req.password, None).await?;

	let request_id = format!("vac-{}", REQUEST_SEQ.fetch_add(1, Ordering::Relaxed));
	let request = json!({
		"op": 6,
		"d": {
			"requestType": req.request_type,
			"requestId": request_id,
			"requestData": req.request_data
		}
	});
	send_json_message(&mut ws, &request).await?;
	loop {
		let msg = next_json_message(&mut ws).await?;
		if msg.get("op").and_then(JsonValue::as_i64) != Some(7) {
			continue;
		}
		let d = msg.get("d").ok_or_else(|| "request response missing d".to_string())?;
		if d.get("requestId").and_then(JsonValue::as_str) != Some(request_id.as_str()) {
			continue;
		}
		let status = d
			.get("requestStatus")
			.ok_or_else(|| "request response missing requestStatus".to_string())?;
		let result = status.get("result").and_then(JsonValue::as_bool).unwrap_or(false);
		let code = status.get("code").and_then(JsonValue::as_i64).unwrap_or(0);
		if !result {
			let comment = status.get("comment").and_then(JsonValue::as_str).unwrap_or("request failed");
			return Err(format!("OBS request failed code={code}: {comment}"));
		}
		let response_data = d.get("responseData").cloned().unwrap_or(JsonValue::Null);
		return Ok(ObsResponse {
			status_code: code,
			response_data,
		});
	}
}

fn make_auth(password: &str) -> impl FnOnce(&JsonValue) -> Result<Option<String>, String> + '_ {
	move |auth| {
		let Some(challenge) = auth.get("challenge").and_then(JsonValue::as_str) else {
			return Ok(None);
		};
		let Some(salt) = auth.get("salt").and_then(JsonValue::as_str) else {
			return Ok(None);
		};
		if password.is_empty() {
			return Err("OBS authentication is required but password input is empty".into());
		}
		Ok(Some(obs_auth_response(password, salt, challenge)))
	}
}

fn obs_auth_response(password: &str, salt: &str, challenge: &str) -> String {
	let secret = STANDARD.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
	STANDARD.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

async fn send_json_message<S>(ws: &mut S, v: &JsonValue) -> Result<(), String>
where
	S: SinkExt<Message> + Unpin,
	<S as futures_util::Sink<Message>>::Error: std::fmt::Display,
{
	ws.send(Message::Text(v.to_string().into()))
		.await
		.map_err(|e| format!("websocket send failed: {e}"))
}

async fn wait_for_op<S>(ws: &mut S, op: i64) -> Result<(), String>
where
	S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	loop {
		let msg = next_json_message(ws).await?;
		if msg.get("op").and_then(JsonValue::as_i64) == Some(op) {
			return Ok(());
		}
	}
}

async fn next_json_message<S>(ws: &mut S) -> Result<JsonValue, String>
where
	S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	while let Some(msg) = ws.next().await {
		let msg = msg.map_err(|e| format!("websocket receive failed: {e}"))?;
		match msg {
			Message::Text(text) => {
				return serde_json::from_str(text.as_str()).map_err(|e| format!("websocket JSON decode failed: {e}"));
			}
			Message::Binary(bytes) => {
				return serde_json::from_slice(&bytes).map_err(|e| format!("websocket binary JSON decode failed: {e}"));
			}
			Message::Close(_) => return Err("websocket closed".into()),
			Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
		}
	}
	Err("websocket ended".into())
}

#[cfg(test)]
mod tests {
	use super::*;
	use tokio::net::TcpListener;

	#[tokio::test]
	async fn explicit_source_capture_transport_never_falls_back_to_another_source() {
		for case in ["success", "membership_denied", "missing_image"] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let url = format!("ws://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				let mut requests = Vec::new();
				let count = if case == "membership_denied" { 1 } else { 2 };
				for index in 0..count {
					let (stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
					let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
					send_json_message(&mut ws, &json!({"op":0,"d":{"rpcVersion":1,"authentication":{"salt":"local-salt","challenge":"local-challenge"}}})).await.unwrap();
					let identify = next_json_message(&mut ws).await.unwrap();
					assert_eq!(identify["op"], 1);
					assert_eq!(identify["d"]["authentication"], obs_auth_response("local-test-only", "local-salt", "local-challenge"));
					send_json_message(&mut ws, &json!({"op":2,"d":{"negotiatedRpcVersion":1}})).await.unwrap();
					let request = next_json_message(&mut ws).await.unwrap();
					assert_eq!(request["op"], 6);
					let expected = if index == 0 {
						("GetSceneItemId", json!({"sceneName":"selected scene","sourceName":"selected game"}))
					} else {
						("GetSourceScreenshot", json!({"sourceName":"selected game","imageFormat":"png","imageWidth":960,"imageHeight":540}))
					};
					assert_eq!(request["d"]["requestType"], expected.0);
					assert_eq!(request["d"]["requestData"], expected.1);
					let success = case != "membership_denied";
					if index == 1 { tokio::time::sleep(Duration::from_millis(40)).await; }
					let response = if index == 0 {json!({"sceneItemId":7})} else if case == "success" {json!({"imageData":"data:image/png;base64,c3ludGhldGlj"})} else {json!({})};
					send_json_message(&mut ws, &json!({"op":7,"d":{"requestId":request["d"]["requestId"],"requestStatus":{"result":success,"code":if success {100}else{600},"comment":"synthetic membership response"},"responseData":response}})).await.unwrap();
					requests.push(request);
				}
				assert!(tokio::time::timeout(Duration::from_millis(150), listener.accept()).await.is_err(), "unexpected fallback/retry connection");
				requests.len()
			});
			let result = get_source_screenshot(&url, "local-test-only", "selected scene", "selected game", "png", 960, 540, 1000).await;
			match case {
				"success" => {
					let captured = result.unwrap();
					assert_eq!(captured.image_data_url, "data:image/png;base64,c3ludGhldGlj");
					let started: jiff::Timestamp = captured.request_started_at.parse().unwrap();
					let received: jiff::Timestamp = captured.response_received_at.parse().unwrap();
					assert!(received >= started);
					assert!(captured.request_elapsed_ms >= 30, "must include server delay");
				},
				"membership_denied" => assert!(result.unwrap_err().contains("not a member")),
				_ => assert!(result.unwrap_err().contains("did not contain imageData")),
			}
			assert_eq!(server.await.unwrap(), if case == "membership_denied" {1} else {2});
		}
	}

	#[test]
	fn obs_auth_response_is_stable() {
		let a = obs_auth_response("password", "salt", "challenge");
		let b = obs_auth_response("password", "salt", "challenge");
		assert_eq!(a, b);
		assert!(!a.is_empty());
	}

	#[tokio::test]
	async fn request_node_no_fire_is_noop() {
		let mut ctx = ExecCtx::default();
		let out = ObsRequestNode
			.execute(&mut ctx, &InputMap::new(), &InputMap::new(), &ExecFireSet::new())
			.await
			.unwrap();
		assert!(out.fired_exec.is_empty());
	}

	#[tokio::test]
	async fn explicit_source_screenshot_rejects_implicit_or_unsafe_selection_before_connecting() {
		let empty = get_source_screenshot("ws://127.0.0.1:1", "", "", "game", "png", 1280, 720, 100).await;
		assert!(empty.unwrap_err().contains("explicitly specified"));
		let format = get_source_screenshot("ws://127.0.0.1:1", "", "scene", "game", "gif", 1280, 720, 100).await;
		assert!(format.unwrap_err().contains("image_format"));
		let dimensions = get_source_screenshot("ws://127.0.0.1:1", "", "scene", "game", "png", 0, 720, 100).await;
		assert!(dimensions.unwrap_err().contains("width and height"));
	}

	#[tokio::test]
	#[ignore = "実OBS、明示scene/source、VAC_TEST_OBS_PASSWORDが必要"]
	async fn real_obs_source_screenshot_from_environment() {
		let password = std::env::var("VAC_TEST_OBS_PASSWORD").expect("VAC_TEST_OBS_PASSWORD");
		let scene = std::env::var("VAC_TEST_OBS_SCENE").expect("VAC_TEST_OBS_SCENE");
		let source = std::env::var("VAC_TEST_OBS_SOURCE").expect("VAC_TEST_OBS_SOURCE");
		let captured = get_source_screenshot("ws://127.0.0.1:4455", &password, &scene, &source, "jpeg", 960, 540, 5_000)
			.await
			.expect("OBS source screenshot");
		let payload = captured
			.image_data_url
			.strip_prefix("data:image/jpeg;base64,")
			.expect("JPEG data URL");
		let bytes = STANDARD.decode(payload).expect("base64 JPEG");
		let image = image::load_from_memory(&bytes).expect("decodable JPEG");
		assert_eq!((image.width(), image.height()), (960, 540));
		if let Some(path) = std::env::var_os("VAC_TEST_OBS_OUTPUT") {
			std::fs::write(path, bytes).expect("write VAC_TEST_OBS_OUTPUT");
		}
	}

	#[test]
	fn common_outputs_include_result_for_success_and_error() {
		let ok = common_success_output(ObsResponse {
			status_code: 100,
			response_data: json!({ "ok": true }),
		});
		match ok.data.get("result").unwrap() {
			SocketValue::Result(result) => {
				assert!(result.ok);
				assert_eq!(result.value.as_deref(), Some(&SocketValue::Json(json!({ "ok": true }))));
			}
			_ => panic!("expected Result"),
		}

		let err = common_error_output("boom");
		match err.data.get("result").unwrap() {
			SocketValue::Result(result) => {
				assert!(!result.ok);
				assert_eq!(result.error.as_deref(), Some("boom"));
				assert_eq!(result.code.as_deref(), Some("obs.request"));
			}
			_ => panic!("expected Result"),
		}
	}

	#[tokio::test]
	async fn scene_node_missing_scene_errors_before_network() {
		let mut ctx = ExecCtx::default();
		let mut fired = ExecFireSet::new();
		fired.insert("exec_in");
		let err = ObsSetCurrentProgramSceneNode
			.execute(&mut ctx, &InputMap::new(), &InputMap::new(), &fired)
			.await
			.unwrap_err();
		assert!(matches!(err, NodeExecError::MissingRequiredInput(_)));
	}

	#[tokio::test]
	async fn call_obs_roundtrips_mock_websocket() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let addr = listener.local_addr().unwrap();
		let server = tokio::spawn(async move {
			let (stream, _) = listener.accept().await.unwrap();
			let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
			ws.send(Message::Text(json!({"op": 0, "d": {"rpcVersion": 1}}).to_string().into()))
				.await
				.unwrap();
			let identify = next_json_message(&mut ws).await.unwrap();
			assert_eq!(identify.get("op").and_then(JsonValue::as_i64), Some(1));
			ws.send(Message::Text(json!({"op": 2, "d": {}}).to_string().into())).await.unwrap();
			let request = next_json_message(&mut ws).await.unwrap();
			assert_eq!(request.get("op").and_then(JsonValue::as_i64), Some(6));
			assert_eq!(request["d"]["requestType"], "SetCurrentProgramScene");
			assert_eq!(request["d"]["requestData"]["sceneName"], "Scene-Gaming");
			let request_id = request["d"]["requestId"].as_str().unwrap();
			ws.send(Message::Text(
				json!({
					"op": 7,
					"d": {
						"requestId": request_id,
						"requestStatus": { "result": true, "code": 100 },
						"responseData": { "ok": true }
					}
				})
				.to_string()
				.into(),
			))
			.await
			.unwrap();
		});
		let resp = call_obs_with_timeout(ObsRequest {
			url: format!("ws://{addr}"),
			password: String::new(),
			request_type: "SetCurrentProgramScene".into(),
			request_data: json!({ "sceneName": "Scene-Gaming" }),
			timeout_ms: 3000,
		})
		.await
		.unwrap();
		assert_eq!(resp.status_code, 100);
		assert_eq!(resp.response_data["ok"], true);
		server.await.unwrap();
	}
}
