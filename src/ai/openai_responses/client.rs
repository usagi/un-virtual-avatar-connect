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
use crate::ai::{chatgpt, gemini_api, own_server::{self, OwnServer}, Provider};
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
	own: Option<Arc<OwnServer>>,
	/// OpenAI のモデルを、API キーではなく ChatGPT のプランで使う。
	chatgpt: bool,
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
			Provider::Own => unreachable!("自分のサーバーはアドレスと組で渡す"),
		}
		self
	}

	/// 以後の要求を、モデル名に関わらずすべてこのサーバーへ送る。
	pub(crate) fn with_own_server(mut self, server: OwnServer) -> Self {
		self.own = Some(Arc::new(server));
		self
	}

	pub(crate) fn with_chatgpt(mut self) -> Self {
		self.chatgpt = true;
		self
	}

	/// このモデルへの要求を、ChatGPT のプランで送るか。
	fn on_plan(&self, model: &str) -> bool {
		self.chatgpt && self.provider(model) == Provider::OpenAi
	}

	fn provider(&self, model: &str) -> Provider {
		if self.own.is_some() { Provider::Own } else { Provider::for_model(model) }
	}

	fn prepare(&self, request: &mut CreateResponseRequest) -> Result<(String, reqwest::RequestBuilder), ResponsesClientError> {
		let (url, req) = if let Some(own) = &self.own {
			own.post(&self.http)
		} else if crate::ai::grok(&request.model) {
			if self.xai.trim().is_empty() {
				return Err(ResponsesClientError::Build("xAI APIキーが未設定です。VAC_XAI_API_KEY を確認してください".into()));
			}
			only_functions(request, "Grok")?;
			use super::types::request::Tool;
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
			own: None,
			chatgpt: false,
			google: "".into(),
			xai: "".into(),
			anthropic: "".into(),
			http: Arc::new(http),
			cfg: Arc::new(cfg),
		})
	}

	/// 既存の `reqwest::Client` を使い回す。VAC 内で http client を共有したい場合に使う。
	pub fn with_http(http: Arc<reqwest::Client>, cfg: ResponsesClientConfig) -> Self {
		Self { own: None, chatgpt: false, anthropic: "".into(), xai: "".into(), google:"".into(), http, cfg: Arc::new(cfg) }
	}

	pub fn config(&self) -> &ResponsesClientConfig {
		&self.cfg
	}

	pub fn http(&self) -> &reqwest::Client {
		&self.http
	}

	/// 要求を送り、成功した応答だけを返す。
	///
	/// 自分のサーバーに断られた時は、訳が分かれば形を変えて送り直す。
	async fn post(&self, request: &mut CreateResponseRequest, stream: bool) -> Result<reqwest::Response, ResponsesClientError> {
		let Some(own) = &self.own else { return self.post_once(request, stream).await };
		only_functions(request, "自分のサーバー")?;
		let mut limits = own.limits();
		loop {
			let mut shaped = request.clone();
			own_server::shape(&mut shaped, limits);
			match self.post_once(&mut shaped, stream).await {
				Err(ResponsesClientError::Api { status, body }) => match limits.after(status, &body, request) {
					Some(next) => limits = next,
					None => return Err(ResponsesClientError::Api { status, body }),
				},
				Ok(response) => {
					if limits != own.limits() {
						log::warn!("AI のモデル {} に合わせて、以後の送り方を変えます: {limits:?}", request.model);
						own.learn(limits);
					}
					return Ok(response);
				}
				result => return result,
			}
		}
	}

	async fn post_once(&self, request: &mut CreateResponseRequest, stream: bool) -> Result<reqwest::Response, ResponsesClientError> {
		if self.on_plan(&request.model) {
			return self.post_on_plan(request).await;
		}
		request.stream = Some(stream);
		let (url, req) = self.prepare(request)?;
		let body = serde_json::to_vec(request).map_err(|e| ResponsesClientError::Encode(e.to_string()))?;
		self.send(&url, req, body, stream).await
	}

	async fn post_on_plan(&self, request: &CreateResponseRequest) -> Result<reqwest::Response, ResponsesClientError> {
		let body = chatgpt::body(request).map_err(ResponsesClientError::Encode)?;
		let body = serde_json::to_vec(&body).map_err(|e| ResponsesClientError::Encode(e.to_string()))?;
		let url = chatgpt::responses_url();
		let mut refused = None;
		loop {
			let token = chatgpt::token(refused.clone()).await?;
			let req = self.http.post(&url).header(reqwest::header::CONTENT_TYPE, "application/json").bearer_auth(&token);
			match self.send(&url, req, body.clone(), true).await {
				// 期限の前に無効になることもある。1度だけ券を更新して送り直す。
				Err(ResponsesClientError::Api { status: 401, .. }) if refused.is_none() => refused = Some(token),
				result => return result,
			}
		}
	}

	async fn send(&self, url: &str, mut req: reqwest::RequestBuilder, body: Vec<u8>, stream: bool) -> Result<reqwest::Response, ResponsesClientError> {
		log::debug!("《ResponsesClient》 POST {url} (body={}B, stream={stream}, timeout={:?})", body.len(), self.cfg.timeout);
		if stream {
			req = req.header(reqwest::header::ACCEPT, "text/event-stream");
		}
		let send_start = std::time::Instant::now();
		let res = req.body(body).send().await.map_err(|e| {
			log::error!("《ResponsesClient》 send() 失敗 url={url} stream={stream} elapsed={:?} err={e}", send_start.elapsed());
			ResponsesClientError::Transport(e.to_string())
		})?;
		let status = res.status();
		log::debug!("《ResponsesClient》 ← status={status} url={url} stream={stream} headers_elapsed={:?}", send_start.elapsed());
		if status.is_success() {
			return Ok(res);
		}
		let body = truncate_error_body(&res.text().await.unwrap_or_default());
		log::warn!("《ResponsesClient》 non-success status={status} body={body}");
		Err(ResponsesClientError::Api { status: status.as_u16(), body })
	}

	/// `POST /v1/responses`（non-stream）。
	///
	/// 呼び出し時に `request.stream` は強制的に `Some(false)` に上書きされる。
	pub async fn create(&self, mut request: CreateResponseRequest) -> Result<Response, ResponsesClientError> {
		if self.on_plan(&request.model) {
			// この経路は、流れでしか返事をくれない。
			let mut events = self.create_stream(request).await?;
			while let Some(event) = events.next().await {
				match event? {
					StreamEvent::Completed { response } | StreamEvent::Incomplete { response } => return Ok(response),
					StreamEvent::Failed { response } => return Err(ResponsesClientError::in_stream(response.error)),
					StreamEvent::Error { error } => return Err(ResponsesClientError::in_stream(Some(error))),
					_ => {}
				}
			}
			return Err(ResponsesClientError::Transport("incomplete stream".into()));
		}
		if matches!(self.provider(&request.model), Provider::Gemini | Provider::Anthropic) {
			let mut events = self.create_stream(request).await?;
			while let Some(event) = events.next().await {
				if let StreamEvent::Completed{response} = event? { return Ok(response); }
			}
			return Err(ResponsesClientError::Transport("incomplete stream".into()));
		}
		let res = self.post(&mut request, false).await?;
		let body_text = res.text().await.map_err(|e| ResponsesClientError::Transport(e.to_string()))?;

		let mut response = serde_json::from_str::<Response>(&body_text).map_err(|e| ResponsesClientError::Decode {
			error: e.to_string(),
			body: truncate_error_body(&body_text),
		})?;
		if self.own.is_some() {
			own_server::unwrap_answer(&mut response);
		}
		Ok(response)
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
		if self.provider(&request.model) == Provider::Anthropic {
			return crate::ai::anthropic_api::send(&self.http, &self.anthropic, request).await;
		}
		if self.provider(&request.model) == Provider::Gemini {
			return gemini_api::send(&self.http,&self.google,request).await;
		}
		let res = self.post(&mut request, true).await?;
		let bytes = res.bytes_stream();
		let events = stream_events(bytes).map(|item: Result<StreamEvent, SseError>| item.map_err(ResponsesClientError::from));
		if self.own.is_none() {
			return Ok(events.boxed());
		}
		let mut answer = own_server::AnswerStream::default();
		Ok(events.map(move |item| item.map(|event| answer.map(event))).boxed())
	}

	fn check_openai(&self) -> Result<(), ResponsesClientError> {
		if self.cfg.api_key.trim().is_empty() && self.cfg.base_url == DEFAULT_BASE_URL {
			return Err(ResponsesClientError::Build("OpenAI API key missing".into()));
		}
		Ok(())
	}
}

/// `allowed_tools` を知らない相手へ、使ってよい関数だけを渡す。
fn only_functions(request: &mut CreateResponseRequest, service: &str) -> Result<(), ResponsesClientError> {
	use super::types::request::{Tool, ToolChoice, ToolChoiceMode};
	if let Some(ToolChoice::Allowed(allowed)) = &request.tool_choice {
		let tools = request.tools.get_or_insert_with(Vec::new);
		tools.retain(|tool| matches!(tool, Tool::Function { name, .. }
			if allowed.tools.iter().any(|a| a.kind == "function" && a.name.as_ref() == Some(name))));
		if tools.is_empty() || allowed.tools.iter().any(|a| a.kind != "function") {
			return Err(ResponsesClientError::Encode(format!("{service}では許可された関数ツールのみ使用できます")));
		}
		request.tool_choice = Some(ToolChoice::Mode(allowed.mode));
	}
	if matches!(request.tool_choice, Some(ToolChoice::Mode(ToolChoiceMode::None))) {
		request.tools = None;
		request.tool_choice = None;
		request.parallel_tool_calls = None;
	}
	if request.tools.iter().flatten().any(|t| !matches!(t, Tool::Function { .. })) {
		return Err(ResponsesClientError::Encode(format!("{service}は関数ツールにのみ対応しています")));
	}
	Ok(())
}

#[test]
fn own_server_gets_every_model_and_only_its_own_key() {
	let client = || ResponsesClient::new(ResponsesClientConfig {
		api_key: "test-openai".into(), organization: Some("test-org".into()), ..Default::default()
	}).unwrap().with_key(Provider::Xai, "test-xai".into());
	for model in ["gemma", "grok-4.7", "claude-sonnet-5-5", "gemini-4-neon"] {
		for (key, header) in [("", None), ("own", Some("Bearer own"))] {
			let client = client().with_own_server(OwnServer::new("http://127.0.0.1:8080", key.into()).unwrap());
			let mut req = CreateResponseRequest { model: model.into(), ..Default::default() };
			let sent = client.prepare(&mut req).unwrap().1.build().unwrap();
			assert_eq!(sent.url().as_str(), "http://127.0.0.1:8080/v1/responses");
			assert_eq!(sent.headers().get("authorization").map(|v| v.to_str().unwrap()), header);
			assert!(!sent.headers().contains_key("OpenAI-Organization"));
		}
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
	assert!(crate::ai::key_name(Provider::Xai,Some("vac_openai_api_key")).is_err());
	assert!(crate::ai::key_name(Provider::Gemini,Some("VAC_XAI_API_KEY")).is_err());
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

	/// 応答を流し始めた後に、提供元が送ってきたエラー。
	#[error("AI stream error (code={code:?}): {message}")]
	Stream { code: Option<String>, kind: Option<String>, message: String },

	#[error(transparent)]
	Login(#[from] chatgpt::LoginError),

	#[error("failed to decode response: {error} (body: {body})")]
	Decode { error: String, body: String },
}

impl ResponsesClientError {
	pub(crate) fn in_stream(error: Option<super::types::response::ErrorObject>) -> Self {
		let error = error.unwrap_or_default();
		Self::Stream { code: error.code, kind: error.kind, message: error.message.unwrap_or_else(|| "unknown".into()) }
	}
}
