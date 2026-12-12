//! Responses API client 本体。
//!
//! # 責務
//!
//! - `POST /v1/responses` を叩いて [`super::types::response::Response`] を返す `create`（non-stream）
//! - `Bearer` 認証 / `OpenAI-Organization` / `OpenAI-Project` ヘッダ
//! - エラー body の truncate を噛ませた構造化エラー
//!
//! ストリーミング（`create_stream`）は **χ-2** で追加予定。
//!
//! `with_http` / `config` / `http` / `serialize_compact` / `idempotency_prefix` 等は
//! 拡張予定の API 面として残しており、現状 VAC ルーティングからは未参照。
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use futures::{StreamExt, stream::BoxStream};
use crate::ai::{gemini_api, Provider};
pub(crate) type Events = BoxStream<'static, Result<StreamEvent, ResponsesClientError>>;
use serde::Serialize;

use super::sse::{stream_events, SseError};
use super::types::request::CreateResponseRequest;
use super::types::response::Response;
use super::types::stream::StreamEvent;
use super::util::truncate_error_body;

/// Responses API エンドポイントのホスト URL（末尾スラッシュなし）。
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

/// 既定タイムアウト（2 分）。ストリーミングを含めても 2 分あれば十分なはず。
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// [`ResponsesClient`] のコンフィグ。
///
/// `crate::*` に依存しないため、VAC 内の `AiConf` からは呼び出し側で
/// 必要フィールドを抽出してこの struct に詰め替える。
#[derive(Debug, Clone)]
pub struct ResponsesClientConfig {
	pub api_key: String,
	pub base_url: String,
	pub organization: Option<String>,
	pub project: Option<String>,
	pub timeout: Duration,
	/// 冪等キー prefix（`Idempotency-Key` ヘッダ用、option）。
	pub idempotency_prefix: Option<String>,
}

impl Default for ResponsesClientConfig {
	fn default() -> Self {
		Self {
			api_key: String::new(),
			base_url: DEFAULT_BASE_URL.to_string(),
			organization: None,
			project: None,
			timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
			idempotency_prefix: None,
		}
	}
}

/// `/v1/responses` を叩く自前 client。`crate::*` には依存しない。
///
/// 複数クエリで `http` を共有できるよう `Arc` 保持している。
#[derive(Clone)]
pub struct ResponsesClient {
	google: Arc<str>,
	xai: Arc<str>,
	anthropic: Arc<str>,
	http: Arc<reqwest::Client>,
	cfg: Arc<ResponsesClientConfig>,
}

impl std::fmt::Debug for ResponsesClient {
	fn fmt(&self,f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ResponsesClient(..)") }
}
impl ResponsesClient {
	pub(crate) fn with_key(mut self, provider: Provider, key: String) -> Self {
		match provider {
			Provider::OpenAi => Arc::make_mut(&mut self.cfg).api_key = key,
			Provider::Gemini => self.google = key.into(),
			Provider::Xai => self.xai = key.into(),
			Provider::Anthropic => self.anthropic = key.into(),
		}
		self
	}

	fn prepare(&self, request: &mut CreateResponseRequest) -> Result<(String, reqwest::RequestBuilder), ResponsesClientError> {
		let (url, req) = if crate::ai::grok(&request.model) {
			if self.xai.trim().is_empty() {
				return Err(ResponsesClientError::Build("xAI APIキーが未設定です。VAC_XAI_API_KEY を確認してください".into()));
			}
			// xAI rejects allowed_tools. Send only authorized local functions.
			use super::types::request::{Tool, ToolChoice, ToolChoiceMode};
			if let Some(ToolChoice::Allowed(allowed)) = &request.tool_choice {
				let tools = request.tools.get_or_insert_with(Vec::new);
				tools.retain(|tool| matches!(tool, Tool::Function { name, .. }
					if allowed.tools.iter().any(|a| a.kind == "function" && a.name.as_ref() == Some(name))));
				if tools.is_empty() || allowed.tools.iter().any(|a| a.kind != "function") {
					return Err(ResponsesClientError::Encode("Grokでは許可された関数ツールのみ使用できます".into()));
				}
				request.tool_choice = Some(ToolChoice::Mode(allowed.mode));
			}
			if matches!(request.tool_choice, Some(ToolChoice::Mode(ToolChoiceMode::None))) {
				request.tools = None;
				request.tool_choice = None;
				request.parallel_tool_calls = None;
			}
			if request.tools.iter().flatten().any(|t| !matches!(t, Tool::Function { .. })) {
				return Err(ResponsesClientError::Encode("Grokは関数ツールにのみ対応しています".into()));
			}
			for tool in request.tools.iter_mut().flatten() {
				if let Tool::Function { name, description, .. } = tool {
					if name == "vac_emit_effect" {
						description.get_or_insert_with(String::new).push_str(
							" Every call produces a real effect. If no effect is requested, omit this call entirely. Never send none or a placeholder."
						);
					}
				}
			}
			request.store = Some(false);
			request.prompt_cache_key = None;
			request.prompt_cache_options = None;
			request.include = None;
			let url = "https://api.x.ai/v1/responses";
			(url.to_owned(), self.http.post(url).bearer_auth(self.xai.as_ref()))
		} else {
			self.check_openai()?;
			let url = format!("{}/responses", self.cfg.base_url.trim_end_matches('/'));
			let mut req = self.http.post(&url).bearer_auth(&self.cfg.api_key);
			if let Some(org) = &self.cfg.organization {
				req = req.header("OpenAI-Organization", org);
			}
			if let Some(project) = &self.cfg.project {
				req = req.header("OpenAI-Project", project);
			}
			(url, req)
		};
		Ok((url, req.header(reqwest::header::CONTENT_TYPE, "application/json")))
	}

	/// 内部 `reqwest::Client` を自前で構築する。
	pub fn new(cfg: ResponsesClientConfig) -> Result<Self, ResponsesClientError> {
		// χ-8 diag: connect と total を別々に設定しておく。total だけだと
		// Windows TLS 交渉が詰まった時に timeout が事実上無限になる事があるため
		// connect_timeout を明示する。
		let connect_timeout = Duration::from_secs(10).min(cfg.timeout);
		let http = reqwest::Client::builder()
			.redirect(reqwest::redirect::Policy::none())
			.timeout(cfg.timeout)
			.connect_timeout(connect_timeout)
			.build()
			.map_err(|e| ResponsesClientError::Build(e.to_string()))?;
		Ok(Self {
			google: "".into(),
			xai: "".into(),
			anthropic: "".into(),
			http: Arc::new(http),
			cfg: Arc::new(cfg),
		})
	}

	/// 既存の `reqwest::Client` を使い回す。VAC 内で http client を共有したい場合に使う。
	pub fn with_http(http: Arc<reqwest::Client>, cfg: ResponsesClientConfig) -> Self {
		Self { anthropic: "".into(), xai: "".into(), google:"".into(), http, cfg: Arc::new(cfg) }
	}

	pub fn config(&self) -> &ResponsesClientConfig {
		&self.cfg
	}

	pub fn http(&self) -> &reqwest::Client {
		&self.http
	}

	/// `POST /v1/responses`（non-stream）。
	///
	/// 呼び出し時に `request.stream` は強制的に `Some(false)` に上書きされる。
	pub async fn create(&self, mut request: CreateResponseRequest) -> Result<Response, ResponsesClientError> {
		if matches!(Provider::for_model(&request.model), Provider::Gemini | Provider::Anthropic) {
			let mut events = self.create_stream(request).await?;
			while let Some(event) = events.next().await {
				if let StreamEvent::Completed{response} = event? { return Ok(response); }
			}
			return Err(ResponsesClientError::Transport("incomplete stream".into()));
		}
		request.stream = Some(false);
		let (url, req) = self.prepare(&mut request)?;
		let body = serde_json::to_vec(&request).map_err(|e| ResponsesClientError::Encode(e.to_string()))?;
		log::debug!(
			"《ResponsesClient》 POST {} (body={}B, stream=false, timeout={:?})",
			url,
			body.len(),
			self.cfg.timeout
		);

		let req = req.body(body);
		let send_start = std::time::Instant::now();
		let res = req.send().await.map_err(|e| {
			log::error!(
				"《ResponsesClient》 send() 失敗 url={} elapsed={:?} err={}",
				url,
				send_start.elapsed(),
				e
			);
			ResponsesClientError::Transport(e.to_string())
		})?;

		let status = res.status();
		log::debug!(
			"《ResponsesClient》 ← status={} url={} headers_elapsed={:?}",
			status,
			url,
			send_start.elapsed()
		);
		let body_text = res.text().await.map_err(|e| ResponsesClientError::Transport(e.to_string()))?;

		if !status.is_success() {
			return Err(ResponsesClientError::Api {
				status: status.as_u16(),
				body: truncate_error_body(&body_text),
			});
		}

		serde_json::from_str::<Response>(&body_text).map_err(|e| ResponsesClientError::Decode {
			error: e.to_string(),
			body: truncate_error_body(&body_text),
		})
	}

	/// `POST /v1/responses`（streaming）。
	///
	/// 呼び出し時に `request.stream` は強制的に `Some(true)` に上書きされる。
	/// 返り値は [`StreamEvent`] の async stream。`[DONE]` 受信または実 stream 終了で
	/// stream が終わる。途中で transport / decode エラーが起きた場合はそのアイテムが
	/// `Err(ResponsesClientError)` として流れ、後続イベントは呼び出し側の方針次第で
	/// 継続 or 打ち切り。
	///
	/// # Errors
	///
	/// - HTTP ステータスが 200 以外: [`ResponsesClientError::Api`]（body は 2048 chars 切り）
	/// - Transport / decode 失敗: stream item として返る（ここの Result とは別レイヤー）
	pub async fn create_stream(
		&self,
		mut request: CreateResponseRequest,
	) -> Result<Events, ResponsesClientError> {
		if Provider::for_model(&request.model) == Provider::Anthropic {
			return crate::ai::anthropic_api::send(&self.http, &self.anthropic, request).await;
		}
		if crate::ai::gemini(&request.model) {
			return gemini_api::send(&self.http,&self.google,request).await;
		}
		request.stream = Some(true);
		let (url, req) = self.prepare(&mut request)?;
		let body = serde_json::to_vec(&request).map_err(|e| ResponsesClientError::Encode(e.to_string()))?;
		log::debug!(
			"《ResponsesClient》 POST {} (body={}B, stream=true, timeout={:?})",
			url,
			body.len(),
			self.cfg.timeout
		);

		let req = req.header(reqwest::header::ACCEPT, "text/event-stream").body(body);
		let send_start = std::time::Instant::now();
		let res = req.send().await.map_err(|e| {
			log::error!(
				"《ResponsesClient》 send() 失敗 (stream) url={} elapsed={:?} err={}",
				url,
				send_start.elapsed(),
				e
			);
			ResponsesClientError::Transport(e.to_string())
		})?;

		let status = res.status();
		log::debug!(
			"《ResponsesClient》 ← status={} url={} (stream) headers_elapsed={:?}",
			status,
			url,
			send_start.elapsed()
		);
		if !status.is_success() {
			let body_text = res.text().await.unwrap_or_default();
			log::warn!(
				"《ResponsesClient》 non-success status={} body={}",
				status,
				truncate_error_body(&body_text)
			);
			return Err(ResponsesClientError::Api {
				status: status.as_u16(),
				body: truncate_error_body(&body_text),
			});
		}

		let bytes = res.bytes_stream();
		Ok(stream_events(bytes).map(|item: Result<StreamEvent, SseError>| item.map_err(ResponsesClientError::from)).boxed())
	}

	fn check_openai(&self) -> Result<(), ResponsesClientError> {
		if self.cfg.api_key.trim().is_empty() && self.cfg.base_url == DEFAULT_BASE_URL {
			return Err(ResponsesClientError::Build("OpenAI API key missing".into()));
		}
		Ok(())
	}
}

#[test]
fn xai_credentials_are_isolated() {
	let client = ResponsesClient::new(ResponsesClientConfig {
		api_key: "test-openai".into(), organization: Some("test-org".into()), ..Default::default()
	}).unwrap();
	let mut req = CreateResponseRequest {model:"grok-4.7".into(), ..Default::default()};
	assert!(client.prepare(&mut req).is_err());
	let client = client.with_key(Provider::Xai,"test-xai".into());
	use super::types::request::{Tool, ToolChoice, ToolChoiceMode};
	let tools: Vec<_> = ["allowed","blocked"].iter().map(|s| Tool::function(*s, serde_json::json!({}), None, None)).collect();
	req.tool_choice = Some(crate::ai::tools::apply_allowed_tools(&tools, &["allowed".into()]).unwrap().0);
	req.tools = Some(tools);
	let x = client.prepare(&mut req).unwrap().1.build().unwrap();
	assert_eq!(req.tools.as_ref().unwrap().len(), 1);
	assert_eq!(req.tools.as_ref().unwrap()[0].name(), "allowed");
	assert_eq!(req.tool_choice, Some(ToolChoice::Mode(ToolChoiceMode::Auto)));
	assert_eq!(x.url().host_str(),Some("api.x.ai"));
	assert_eq!(x.headers()["authorization"],"Bearer test-xai");
	assert!(!x.headers().contains_key("OpenAI-Organization"));
	req.model="gpt-6-luna".into();
	let o = client.prepare(&mut req).unwrap().1.build().unwrap();
	assert_eq!(o.headers()["authorization"],"Bearer test-openai");
	assert!(crate::ai::key_name("grok-4.3",Some("vac_openai_api_key")).is_err());
	assert!(crate::ai::key_name("gemini-4-neon",Some("VAC_XAI_API_KEY")).is_err());
}

impl From<SseError> for ResponsesClientError {
	fn from(e: SseError) -> Self {
		match e {
			SseError::Json { kind, error, body } => ResponsesClientError::Decode {
				error: format!("{kind}: {error}"),
				body,
			},
			SseError::Transport(msg) => ResponsesClientError::Transport(msg),
		}
	}
}

/// 一度だけ JSON シリアライズしてログに流すためのヘルパ（デバッグ用途）。
/// `log::trace!` で body を見たいときに使う。pub 保持するが公開 API としては補助。
pub fn serialize_compact<T: Serialize>(value: &T) -> Result<String, ResponsesClientError> {
	serde_json::to_string(value).map_err(|e| ResponsesClientError::Encode(e.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum ResponsesClientError {
	#[error("failed to build HTTP client: {0}")]
	Build(String),

	#[error("failed to encode request: {0}")]
	Encode(String),

	#[error("transport error: {0}")]
	Transport(String),

	#[error("AI API error ({status}): {body}")]
	Api { status: u16, body: String },

	#[error("failed to decode response: {error} (body: {body})")]
	Decode { error: String, body: String },
}
