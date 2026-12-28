//! 利用者が自分で動かしている、OpenAI 互換の AI サーバー(llama.cpp、Ollama、LM Studio など)。
//!
//! モデル名からは相手を決められないので、persona の `server_url` があれば必ずこのサーバーへ送る。
//! ほかの AI サービスの鍵は渡さない。

use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};

use super::openai_responses::types::{
	input::{InputContent, InputContentPart, InputItem},
	request::{CreateResponseRequest, TextFormat, Tool, ToolChoice, ToolChoiceMode},
	response::{MessageContent, OutputItem, Response},
	stream::StreamEvent,
};

pub(crate) const ENV_KEY: &str = "VAC_OWN_SERVER_API_KEY";
/// モデルを読み込む所から始まると、最初の返事まで分単位でかかる。
pub(crate) const TIMEOUT: Duration = Duration::from_secs(300);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_LIMIT: usize = 1 << 20;
/// 返事を道具として受け取る時の名前。
const ANSWER: &str = "vac_answer";
const NO_IMAGE: &str = "(画像あり。このモデルは画像を読めない)";

pub(crate) struct OwnServer {
	base: String,
	key: String,
	limits: Mutex<Limits>,
}

/// このサーバーとモデルに断られて分かった事。同じ断られ方を繰り返さない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Limits {
	/// 画像を読めない。
	text_only: bool,
	/// 答えの形の指定と道具を、同時には受け取れない。返事も道具として受け取る。
	answer_as_tool: bool,
}

impl Limits {
	/// 断られた訳から、送り直す時の形を決める。直しようがなければ `None`。
	pub(crate) fn after(self, status: u16, body: &str, request: &CreateResponseRequest) -> Option<Self> {
		if !matches!(status, 400 | 415 | 422 | 500 | 501) {
			return None;
		}
		let body = body.to_ascii_lowercase();
		let says = |words: &[&str]| words.iter().any(|word| body.contains(word));
		if !self.answer_as_tool && says(&["tool"]) && schema(request).is_some() && request.tools.iter().flatten().next().is_some() {
			return Some(Self { answer_as_tool: true, ..self });
		}
		if !self.text_only && says(&["image", "mmproj", "vision", "multimodal"]) && has_images(request) {
			return Some(Self { text_only: true, ..self });
		}
		None
	}
}

impl OwnServer {
	pub(crate) fn new(url: &str, key: String) -> Result<Self> {
		Ok(Self { base: normalize_url(url)?, key, limits: Mutex::default() })
	}

	pub(crate) fn post(&self, http: &reqwest::Client) -> (String, reqwest::RequestBuilder) {
		let url = format!("{}/responses", self.base);
		let request = with_key(http.post(&url).timeout(TIMEOUT), &self.key);
		(url, request)
	}

	pub(crate) fn limits(&self) -> Limits {
		*self.limits.lock().unwrap_or_else(|e| e.into_inner())
	}

	/// 送り直して通った形を、次からは初めから使う。
	pub(crate) fn learn(&self, limits: Limits) {
		*self.limits.lock().unwrap_or_else(|e| e.into_inner()) = limits;
	}
}

fn with_key(request: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
	if key.trim().is_empty() { request } else { request.bearer_auth(key.trim()) }
}

/// 貼り付けられがちな形を受け入れ、`…/v1` までのアドレスにそろえる。
pub(crate) fn normalize_url(text: &str) -> Result<String> {
	let text = text.trim();
	ensure!(!text.is_empty(), "AIサーバーのアドレスを入力してください");
	let full = if text.contains("://") { text.to_string() } else { format!("{}://{text}", default_scheme(text)) };
	let url = reqwest::Url::parse(&full).map_err(|_| anyhow!("AIサーバーのアドレスを読み取れません"))?;
	ensure!(matches!(url.scheme(), "http" | "https") && url.host_str().is_some(), "AIサーバーのアドレスは http:// か https:// で始めてください");
	ensure!(url.username().is_empty() && url.password().is_none(), "AIサーバーのアドレスに名前やパスワードを書かないでください");
	ensure!(url.query().is_none() && url.fragment().is_none(), "AIサーバーのアドレスに ? や # は使えません");
	let mut path = url.path().trim_end_matches('/');
	for end in ["/chat/completions", "/responses", "/models"] {
		path = path.strip_suffix(end).unwrap_or(path);
	}
	let path = if path.is_empty() { "/v1" } else { path };
	Ok(format!("{}{path}", url.origin().ascii_serialization()))
}

/// 手元の相手は、たいてい暗号化なしで待っている。名前で呼ぶ外の相手へは、暗号化を先に選ぶ。
fn default_scheme(text: &str) -> &'static str {
	let host = text.split(['/', ':']).next().unwrap_or_default();
	let local = host.eq_ignore_ascii_case("localhost") || text.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok();
	if local { "http" } else { "https" }
}

/// 自分のサーバーのモデルへ渡せる形にそろえる。
///
/// 多くのモデルのひな形は、指示の文が先頭に1つだけある事を求める。視聴者の言葉と混ざらないよう、
/// 途中の指示も会話の中へは入れず、先頭の1つへまとめる。
pub(crate) fn shape(request: &mut CreateResponseRequest, limits: Limits) {
	request.store = Some(false);
	request.reasoning = None;
	request.include = None;
	request.prompt_cache_key = None;
	request.prompt_cache_options = None;
	let mut rules = Vec::new();
	rules.extend(request.instructions.take());
	let mut rest = Vec::with_capacity(request.input.len() + 1);
	for item in std::mem::take(&mut request.input) {
		match item {
			InputItem::Message { role, content } if role == "system" || role == "developer" => rules.push(plain(content)),
			InputItem::Reasoning { .. } => {}
			item => rest.push(item),
		}
	}
	rules.retain(|rule| !rule.trim().is_empty());
	if !rules.is_empty() {
		rest.insert(0, InputItem::message("system", rules.join("\n\n")));
	}
	request.input = rest;
	if limits.text_only {
		drop_images(request);
	}
	if limits.answer_as_tool && request.tools.iter().flatten().next().is_some() {
		answer_as_tool(request);
	}
}

fn schema(request: &CreateResponseRequest) -> Option<&serde_json::Value> {
	match request.text.as_ref()?.format.as_ref()? {
		TextFormat::JsonSchema { schema, .. } => Some(schema),
		_ => None,
	}
}

/// 答えの形を、必ずどれかを呼ぶ道具の1つに替える。
fn answer_as_tool(request: &mut CreateResponseRequest) {
	let Some(parameters) = schema(request).cloned() else { return };
	request.text = None;
	request.tools.get_or_insert_default().push(Tool::Function {
		name: ANSWER.into(),
		description: Some("Give your final answer. Always finish by calling this. Use another tool first only when the conversation asks for what it does.".into()),
		parameters,
		strict: Some(true),
	});
	request.tool_choice = Some(ToolChoice::Mode(ToolChoiceMode::Required));
	request.parallel_tool_calls = Some(false);
}

/// 道具として届いた返事を、ふつうの返事へ戻す。
pub(crate) fn unwrap_answer(response: &mut Response) {
	for item in &mut response.output {
		unwrap_item(item);
	}
}

fn unwrap_item(item: &mut OutputItem) -> bool {
	let OutputItem::FunctionCall { id, status, name, arguments, .. } = item else { return false };
	if name != ANSWER {
		return false;
	}
	*item = OutputItem::Message {
		id: std::mem::take(id),
		status: status.take(),
		role: "assistant".into(),
		content: vec![MessageContent::OutputText { text: std::mem::take(arguments), annotations: None }],
	};
	true
}

/// 流れて届く途中の返事も、書かれた順に読み上げへ回せるように戻す。
#[derive(Default)]
pub(crate) struct AnswerStream {
	item: Option<String>,
}

impl AnswerStream {
	pub(crate) fn map(&mut self, mut event: StreamEvent) -> StreamEvent {
		match &mut event {
			StreamEvent::OutputItemAdded { item, .. } => {
				let id = if let OutputItem::FunctionCall { id, .. } = &*item { id.clone() } else { String::new() };
				if unwrap_item(item) {
					self.item = Some(id);
				}
			}
			StreamEvent::OutputItemDone { item, .. } => drop(unwrap_item(item)),
			StreamEvent::Completed { response } | StreamEvent::Incomplete { response } => unwrap_answer(response),
			_ => {}
		}
		let ours = |id: &str| self.item.as_deref() == Some(id);
		match event {
			StreamEvent::FunctionCallArgumentsDelta { item_id, output_index, delta } if ours(&item_id) => {
				StreamEvent::OutputTextDelta { item_id, output_index, content_index: 0, delta }
			}
			StreamEvent::FunctionCallArgumentsDone { item_id, output_index, arguments } if ours(&item_id) => {
				StreamEvent::OutputTextDone { item_id, output_index, content_index: 0, text: arguments }
			}
			event => event,
		}
	}
}

fn plain(content: InputContent) -> String {
	match content {
		InputContent::Text(text) => text,
		InputContent::Parts(parts) => {
			let texts: Vec<_> = parts
				.into_iter()
				.filter_map(|part| match part {
					InputContentPart::InputText { text, .. } => Some(text),
					InputContentPart::InputImage { .. } => None,
				})
				.collect();
			texts.join("\n")
		}
	}
}

fn has_images(request: &CreateResponseRequest) -> bool {
	request.input.iter().any(|item| {
		matches!(item, InputItem::Message { content: InputContent::Parts(parts), .. } if parts.iter().any(|p| matches!(p, InputContentPart::InputImage { .. })))
	})
}

/// 画像を、画像があった事だけを伝える文に替える。
fn drop_images(request: &mut CreateResponseRequest) {
	for item in &mut request.input {
		let InputItem::Message { content: InputContent::Parts(parts), .. } = item else { continue };
		for part in parts {
			if matches!(part, InputContentPart::InputImage { .. }) {
				*part = InputContentPart::InputText { text: NO_IMAGE.into(), prompt_cache_breakpoint: None };
			}
		}
	}
}

/// 一覧を読めなかった訳。窓が言葉を選べるよう、短い名前も持つ。
#[derive(Debug)]
pub(crate) struct ListError {
	pub kind: &'static str,
	pub detail: String,
}

/// サーバーが持っているモデルの名前。
pub(crate) async fn models(url: &str, key: &str) -> Result<Vec<String>, ListError> {
	let fail = |kind, detail: String| ListError { kind, detail };
	let base = normalize_url(url).map_err(|e| fail("bad_address", e.to_string()))?;
	let http = reqwest::Client::builder()
		.redirect(reqwest::redirect::Policy::none())
		.timeout(LIST_TIMEOUT)
		.build()
		.map_err(|e| fail("no_answer", e.to_string()))?;
	let mut response = with_key(http.get(format!("{base}/models")), key).send().await.map_err(|e| fail("no_answer", e.without_url().to_string()))?;
	match response.status().as_u16() {
		200 => {}
		code @ (401 | 403) => return Err(fail("key", format!("HTTP {code}"))),
		code => return Err(fail("not_openai", format!("HTTP {code}"))),
	}
	let mut body = Vec::new();
	while let Some(chunk) = response.chunk().await.map_err(|e| fail("no_answer", e.without_url().to_string()))? {
		if body.len() + chunk.len() > LIST_LIMIT {
			return Err(fail("not_openai", "一覧が大きすぎる".into()));
		}
		body.extend_from_slice(&chunk);
	}
	parse_models(&body).map_err(|e| fail("not_openai", e.to_string()))
}

fn parse_models(body: &[u8]) -> Result<Vec<String>> {
	let value: serde_json::Value = serde_json::from_slice(body).context("JSON ではない")?;
	let data = value.get("data").and_then(|v| v.as_array()).context("data がない")?;
	let mut ids: Vec<String> = data.iter().filter_map(|m| m.get("id")?.as_str()).filter(|id| !id.is_empty() && id.chars().count() <= 120).map(str::to_string).collect();
	ids.sort();
	ids.dedup();
	Ok(ids)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pasted_addresses_become_one_base() {
		for (typed, base) in [
			("http://127.0.0.1:8080", "http://127.0.0.1:8080/v1"),
			(" http://127.0.0.1:8080/v1/ ", "http://127.0.0.1:8080/v1"),
			("localhost:11434", "http://localhost:11434/v1"),
			("192.168.0.5:1234/v1/chat/completions", "http://192.168.0.5:1234/v1"),
			("llm.example.test", "https://llm.example.test/v1"),
			("https://llm.example.test/api/v1/llm/models", "https://llm.example.test/api/v1/llm"),
			("[::1]:8080", "http://[::1]:8080/v1"),
		] {
			assert_eq!(normalize_url(typed).unwrap(), base, "{typed}");
		}
		for bad in ["", "ftp://a/v1", "https://me:pw@a.test/v1", "https://a.test/v1?key=x", "http://"] {
			assert!(normalize_url(bad).is_err(), "{bad}");
		}
	}

	#[test]
	fn rules_gather_at_the_top_and_viewer_words_stay_theirs() {
		let mut request = CreateResponseRequest {
			input: vec![
				InputItem::message("developer", "役割"),
				InputItem::message("user", "こんにちは"),
				InputItem::message("system", "今日は12月"),
				InputItem::Message { role: "user".into(), content: InputContent::Parts(vec![InputContentPart::InputImage { image_url: "data:x".into(), detail: None }]) },
			],
			prompt_cache_key: Some("k".into()),
			..Default::default()
		};
		shape(&mut request, Limits::default());
		assert_eq!(request.input[0], InputItem::message("system", "役割\n\n今日は12月"));
		assert_eq!(request.input[1], InputItem::message("user", "こんにちは"));
		assert_eq!(request.input.len(), 3);
		assert!(request.prompt_cache_key.is_none() && request.store == Some(false));
		assert_eq!(Limits::default().after(503, "image input is not supported", &request), None);
		assert_eq!(Limits::default().after(500, "out of memory", &request), None);
		let limits = Limits::default().after(500, "image input is not supported", &request).unwrap();
		shape(&mut request, limits);
		assert!(limits.text_only && !has_images(&request));
	}

	#[test]
	fn an_answer_can_travel_as_a_tool_and_come_back() {
		use super::super::openai_responses::types::request::TextConfig;
		let schema = serde_json::json!({"type": "object"});
		let mut request = CreateResponseRequest {
			text: Some(TextConfig { format: Some(TextFormat::JsonSchema { name: "turn".into(), schema: schema.clone(), strict: Some(true), description: None }) }),
			..Default::default()
		};
		let refusal = "Cannot use response_format or json_schema with tools.";
		assert_eq!(Limits::default().after(400, refusal, &request), None, "道具がなければ、形を変えても直らない");
		request.tools = Some(vec![Tool::function("vac_ping", schema, None, None)]);
		let limits = Limits::default().after(400, refusal, &request).unwrap();
		assert_eq!(limits.after(400, refusal, &request), None);
		shape(&mut request, limits);
		assert!(request.text.is_none() && request.tool_choice == Some(ToolChoice::Mode(ToolChoiceMode::Required)));
		assert_eq!(request.tools.as_ref().unwrap().last().unwrap().name(), ANSWER);

		let call = |name: &str| OutputItem::FunctionCall { id: name.into(), status: None, call_id: "c".into(), name: name.into(), arguments: "{}".into() };
		let mut stream = AnswerStream::default();
		for (name, answer) in [("vac_ping", false), (ANSWER, true)] {
			stream.map(StreamEvent::OutputItemAdded { output_index: 0, item: call(name) });
			let delta = stream.map(StreamEvent::FunctionCallArgumentsDelta { item_id: name.into(), output_index: 0, delta: "{".into() });
			assert_eq!(matches!(delta, StreamEvent::OutputTextDelta { .. }), answer);
			let done = stream.map(StreamEvent::Completed { response: Response { output: vec![call(name)], ..Default::default() } });
			let StreamEvent::Completed { response } = done else { panic!() };
			assert_eq!(matches!(response.output[0], OutputItem::Message { .. }), answer);
		}
	}

	#[test]
	fn the_model_list_needs_the_openai_shape() {
		assert_eq!(parse_models(br#"{"data":[{"id":"b"},{"id":"a"},{"id":"a"},{}]}"#).unwrap(), ["a", "b"]);
		assert!(parse_models(b"<html>").is_err());
		assert!(parse_models(b"{}").is_err());
	}
}
