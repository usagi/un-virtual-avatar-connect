//! Native Claude Messages adapter. Only user-facing text reaches the speech decoder.
use super::openai_responses::{ResponsesClientError as Error, client::Events, types::*};
use eventsource_stream::Eventsource;
use futures::StreamExt;
use serde_json::{Value, json};

fn invalid() -> Error {
	Error::Encode("Claude の入力またはツール設定を確認してください".into())
}
fn bad_stream() -> Error {
	Error::Transport("Claude の応答が不完全または形式不正です".into())
}

// Claude's grammar cannot express these limits. Retain them as instructions and
// enforce them locally before accepting the decision or dispatching a tool.
const BOUNDS: [&str; 6] = ["minimum", "maximum", "minLength", "maxLength", "minItems", "maxItems"];
fn grammar(spec: &Value) -> Value {
	let mut s = spec.clone();
	let Some(obj) = s.as_object_mut() else { return s };
	if obj.contains_key("enum") && obj.get("type").is_some_and(Value::is_array) {
		obj.remove("type");
	}
	for k in BOUNDS {
		if let Some(n) = obj.remove(k) {
			let d = obj.get("description").and_then(Value::as_str).unwrap_or("");
			obj.insert("description".into(), json!(format!("{d} {k}: {n}.")));
		}
	}
	if let Some(p) = obj.get_mut("properties").and_then(Value::as_object_mut) {
		for v in p.values_mut() {
			*v = grammar(v);
		}
	}
	if let Some(items) = obj.get_mut("items") {
		*items = grammar(items);
	}
	s
}
fn within(spec: &Value, v: &Value) -> bool {
	if let Some(options) = spec["enum"].as_array()
		&& !options.contains(v)
	{
		return false;
	}
	if v.is_null() {
		return true;
	}
	let n = match v {
		Value::String(s) => Some(s.chars().count() as f64),
		Value::Array(a) => Some(a.len() as f64),
		_ => v.as_f64(),
	};
	if let Some(n) = n {
		for (i, k) in BOUNDS.iter().enumerate() {
			if let Some(limit) = spec[*k].as_f64()
				&& (if i % 2 == 0 { n < limit } else { n > limit })
			{
				return false;
			}
		}
	}
	match v {
		Value::Object(map) => map.iter().all(|(k, val)| within(&spec["properties"][k], val)),
		Value::Array(a) => a.iter().all(|item| within(&spec["items"], item)),
		_ => true,
	}
}
fn build(r: &CreateResponseRequest) -> Result<(Value, Decoder), Error> {
	let mut messages: Vec<Value> = Vec::new();
	let mut system: Vec<&str> = r.instructions.iter().map(String::as_str).collect();
	for item in &r.input {
		let (role, blocks) = match item {
			InputItem::Message { role, content } => {
				let mut blocks = Vec::new();
				let sys = matches!(role.as_str(), "developer" | "system");
				match content {
					InputContent::Text(s) if sys => system.push(s),
					InputContent::Text(s) => {
						if !s.trim().is_empty() {
							blocks.push(json!({"type":"text","text":s}));
						}
					}
					InputContent::Parts(parts) => {
						for part in parts {
							match part {
								InputContentPart::InputText { text, .. } if sys => system.push(text),
								InputContentPart::InputText { text, .. } => {
									if !text.trim().is_empty() {
										blocks.push(json!({"type":"text","text":text}));
									}
								}
								InputContentPart::InputImage { image_url, .. } => {
									if role != "user" {
										return Err(invalid());
									}
									let (mime, data) = image_url
										.strip_prefix("data:")
										.and_then(|s| s.split_once(";base64,"))
										.filter(|(m, _)| matches!(*m, "image/jpeg" | "image/png" | "image/webp" | "image/gif"))
										.ok_or_else(invalid)?;
									blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":data}}));
								}
							}
						}
					}
				}
				if sys || blocks.is_empty() {
					continue;
				}
				if !matches!(role.as_str(), "assistant" | "user") {
					return Err(invalid());
				}
				(role.as_str(), blocks)
			}
			InputItem::FunctionCall { call_id, name, arguments } => {
				let input: Value = serde_json::from_str(arguments).map_err(|_| invalid())?;
				("assistant", vec![json!({"type":"tool_use","id":call_id,"name":name,"input":input})])
			}
			InputItem::FunctionCallOutput { call_id, output } => {
				("user", vec![json!({"type":"tool_result","tool_use_id":call_id,"content":output})])
			}
			_ => return Err(invalid()),
		};
		if let Some(last) = messages.last_mut()
			&& last["role"] == role
		{
			last["content"].as_array_mut().ok_or_else(invalid)?.extend(blocks);
		} else {
			messages.push(json!({"role":role,"content":blocks}));
		}
	}
	let mut decoder = Decoder::default();
	let effort = r.reasoning.as_ref().and_then(|x| x.effort).unwrap_or(ReasoningEffort::Low);
	if !super::model_policy::reasoning_effort_supported(&r.model, effort) {
		return Err(invalid());
	}
	let mut body = json!({"model":r.model,"max_tokens":r.max_output_tokens.unwrap_or(1600),"messages":messages,"stream":true,"output_config":{"effort":effort}});
	match r.text.as_ref().and_then(|t| t.format.as_ref()) {
		Some(TextFormat::JsonSchema { schema, .. }) => {
			body["output_config"]["format"] = json!({"type":"json_schema","schema":grammar(schema)});
			decoder.schema = Some(schema.clone());
		}
		Some(TextFormat::JsonObject) => system.push("Return only a valid JSON object."),
		_ => {}
	}
	if !system.is_empty() {
		body["system"] = json!(system.join("\n\n"));
	}
	let mode = match &r.tool_choice {
		Some(ToolChoice::Mode(m)) => *m,
		Some(ToolChoice::Allowed(a)) => a.mode,
		Some(ToolChoice::Named(NamedToolChoice::Function { .. })) => ToolChoiceMode::Required,
		Some(_) => return Err(invalid()),
		None => ToolChoiceMode::Auto,
	};
	let mut tools = vec![];
	if mode != ToolChoiceMode::None {
		for tool in r.tools.iter().flatten() {
			let Tool::Function {
				name,
				description,
				parameters,
				strict,
			} = tool
			else {
				return Err(invalid());
			};
			match &r.tool_choice {
				Some(ToolChoice::Allowed(a)) if !a.tools.iter().any(|t| t.kind == "function" && t.name.as_ref() == Some(name)) => continue,
				Some(ToolChoice::Named(NamedToolChoice::Function { name: n })) if n != name => continue,
				_ => {}
			}
			tools.push(json!({"name":name,"description":description.as_deref().unwrap_or(name),"input_schema":grammar(parameters),"strict":strict.unwrap_or(false)}));
			decoder.allowed.insert(name.clone(), parameters.clone());
		}
	}
	if !tools.is_empty() {
		body["tools"] = Value::Array(tools);
		body["tool_choice"] = json!({"type":if mode==ToolChoiceMode::Required{"any"}else{"auto"},"disable_parallel_tool_use":r.parallel_tool_calls==Some(false)});
	} else if mode == ToolChoiceMode::Required {
		return Err(invalid());
	}
	Ok((body, decoder))
}

#[derive(Default)]
struct Decoder {
	allowed: std::collections::HashMap<String, Value>,
	schema: Option<Value>,
	block: Option<(u32, Value, String)>,
	response: Response,
	text: String,
	stop: Option<String>,
	done: bool,
}
impl Decoder {
	fn decode(&mut self, v: Value) -> Result<Option<StreamEvent>, Error> {
		let index = || v["index"].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(bad_stream);
		match v["type"].as_str() {
			Some("message_start") => {
				let m = &v["message"];
				self.response.id = m["id"].as_str().ok_or_else(bad_stream)?.into();
				self.response.model = m["model"].as_str().map(String::from);
				let u = &m["usage"];
				let input_tokens = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
					.iter()
					.map(|k| u[*k].as_u64().unwrap_or(0) as u32)
					.sum();
				self.response.usage = Some(Usage {
					input_tokens,
					input_tokens_details: Some(UsageInputDetails {
						cached_tokens: u["cache_read_input_tokens"].as_u64().unwrap_or_default() as u32,
						cache_write_tokens: u["cache_creation_input_tokens"].as_u64().unwrap_or_default() as u32,
					}),
					..Default::default()
				});
			}
			Some("content_block_start") => {
				if self.block.is_some() {
					return Err(bad_stream());
				}
				self.block = Some((index()?, v["content_block"].clone(), String::new()));
			}
			Some("content_block_delta") => {
				let (i, b, args) = self.block.as_mut().ok_or_else(bad_stream)?;
				if index()? != *i {
					return Err(bad_stream());
				}
				let d = &v["delta"];
				match d["type"].as_str() {
					Some("text_delta") if b["type"] == "text" => {
						let delta = d["text"].as_str().ok_or_else(bad_stream)?.to_owned();
						self.text.push_str(&delta);
						return Ok(Some(StreamEvent::OutputTextDelta {
							item_id: self.response.id.clone(),
							output_index: *i,
							content_index: 0,
							delta,
						}));
					}
					Some("input_json_delta") if b["type"] == "tool_use" => {
						args.push_str(d["partial_json"].as_str().ok_or_else(bad_stream)?)
					}
					_ => {}
				}
			}
			Some("content_block_stop") => {
				let (i, b, args) = self.block.take().ok_or_else(bad_stream)?;
				if i != index()? {
					return Err(bad_stream());
				}
				if b["type"] == "tool_use" {
					let name = b["name"].as_str().ok_or_else(bad_stream)?;
					let spec = self.allowed.get(name).ok_or_else(bad_stream)?;
					let id = b["id"].as_str().ok_or_else(bad_stream)?.to_owned();
					let input = if args.is_empty() {
						b["input"].clone()
					} else {
						serde_json::from_str(&args).map_err(|_| bad_stream())?
					};
					if !input.is_object() || !within(spec, &input) {
						return Err(bad_stream());
					}
					self.response.output.push(OutputItem::FunctionCall {
						id: id.clone(),
						call_id: id,
						name: name.into(),
						status: None,
						arguments: input.to_string(),
					});
				}
			}
			Some("message_delta") => {
				self.stop = v["delta"]["stop_reason"].as_str().map(String::from);
				let u = self.response.usage.as_mut().ok_or_else(bad_stream)?;
				u.output_tokens = v["usage"]["output_tokens"].as_u64().unwrap_or_default() as u32;
				u.total_tokens = u.input_tokens.saturating_add(u.output_tokens);
			}
			Some("message_stop") => {
				if self.block.is_some() {
					return Err(bad_stream());
				}
				match self.stop.as_deref() {
					Some("tool_use") if !self.response.output.is_empty() => {}
					Some("end_turn") if self.response.output.is_empty() => {
						if let Some(spec) = &self.schema {
							let result = serde_json::from_str(&self.text).map_err(|_| bad_stream())?;
							if !within(spec, &result) {
								return Err(bad_stream());
							}
						}
					}
					_ => return Err(bad_stream()),
				}
				self.done = true;
				self.response.status = Some(ResponseStatus::Completed);
				self.response.output_text = Some(std::mem::take(&mut self.text));
				return Ok(Some(StreamEvent::Completed {
					response: std::mem::take(&mut self.response),
				}));
			}
			Some("error") | None => return Err(bad_stream()),
			_ => {}
		}
		Ok(None)
	}
}
pub(super) fn send<'a>(
	http: &'a reqwest::Client,
	key: &'a str,
	request: CreateResponseRequest,
) -> futures::future::BoxFuture<'a, Result<Events, Error>> {
	Box::pin(send_request(http, key, request))
}

async fn send_request(http: &reqwest::Client, key: &str, request: CreateResponseRequest) -> Result<Events, Error> {
	if key.trim().is_empty() {
		return Err(Error::Build(
			"Claude APIキーが未設定です。VAC_ANTHROPIC_API_KEY を確認してください".into(),
		));
	}
	let mut header =
		reqwest::header::HeaderValue::from_str(key.trim()).map_err(|_| Error::Build("Claude APIキーの形式が不正です".into()))?;
	header.set_sensitive(true);
	let (body, decoder) = build(&request)?;
	let response = http
		.post("https://api.anthropic.com/v1/messages")
		.header("x-api-key", header)
		.header("anthropic-version", "2023-06-01")
		.header("Content-Type", "application/json")
		.header("Accept", "text/event-stream")
		.body(body.to_string())
		.send()
		.await
		.map_err(|e| Error::Transport(e.without_url().to_string()))?;
	let status = response.status();
	if !status.is_success() {
		let hint = match status.as_u16() {
			402 => "Claude Consoleで残高を確認してください",
			429 => "Claude Consoleで利用上限を確認してください",
			503 | 529 => "混雑しています。時間をおいて再試行してください",
			401 | 403 => "キーとプロジェクトの権限を確認してください",
			_ => "モデルとリクエスト設定を確認してください",
		};
		return Err(Error::Api {
			status: status.as_u16(),
			body: format!("Claude {hint}"),
		});
	}
	let events = response.bytes_stream().eventsource().boxed();
	Ok(
		futures::stream::try_unfold((events, decoder), |(mut events, mut state)| async move {
			if state.done {
				return Ok(None);
			}
			while let Some(event) = events.next().await {
				let event = event.map_err(|_| bad_stream())?;
				let v = serde_json::from_str(&event.data).map_err(|_| bad_stream())?;
				if let Some(ev) = state.decode(v)? {
					return Ok(Some((ev, (events, state))));
				}
			}
			Err(bad_stream())
		})
		.boxed(),
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn claude_grammar_keeps_local_limits() {
		let s = json!({"type":"array","maxItems":1,"items":{"type":"object","properties":{
		"duration":{"type":["integer","null"],"minimum":100,"maximum":2000},
		"name":{"type":["string","null"],"enum":["smile",null]}
		}}});
		let wire = grammar(&s);
		assert!(wire.get("maxItems").is_none());
		assert!(wire["items"]["properties"]["name"].get("type").is_none());
		assert!(within(&s, &json!([{"duration":100,"name":null}])));
		assert!(!within(&s, &json!([{"duration":2001}])));
		assert!(!within(&s, &json!([{}, {}])));
	}
	#[test]
	fn claude_allowed_tools_and_roundtrip() {
		let tools: Vec<_> = ["ping", "blocked"]
			.into_iter()
			.map(|s| Tool::function(s, json!({"type":"object"}), None, Some(true)))
			.collect();
		let choice = crate::ai::tools::apply_allowed_tools(&tools, &["ping".into()]).unwrap().0;
		let r = CreateResponseRequest {
			model: "claude-haiku-5-5".into(),
			tools: Some(tools),
			tool_choice: Some(choice),
			input: vec![
				InputItem::message("developer", "instructions"),
				InputItem::message("user", "ping"),
				InputItem::FunctionCall {
					call_id: "a".into(),
					name: "ping".into(),
					arguments: "{}".into(),
				},
				InputItem::FunctionCallOutput {
					call_id: "a".into(),
					output: "ok".into(),
				},
			],
			..Default::default()
		};
		let (v, mut d) = build(&r).unwrap();
		assert_eq!(v["system"], "instructions");
		assert_eq!(v["messages"][2]["content"][0]["tool_use_id"], "a");
		assert_eq!(v["tools"].as_array().unwrap().len(), 1);
		assert_eq!(v["tools"][0]["name"], "ping");
		for name in ["ping", "blocked"] {
			d.decode(json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"b","name":name}}))
				.unwrap();
			for delta in ["{", "}"] {
				d.decode(json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":delta}}))
					.unwrap();
			}
			assert_eq!(d.decode(json!({"type":"content_block_stop","index":0})).is_ok(), name == "ping");
		}
		assert_eq!(d.response.output.len(), 1);
		assert!(d.decode(json!({"type":"message_stop"})).is_err());
	}
	#[tokio::test]
	async fn claude_never_falls_back_to_other_keys() {
		use super::super::{
			Provider, key_name,
			openai_responses::{ResponsesClient, ResponsesClientConfig},
		};
		let model = "claude-sonnet-5-5";
		assert_eq!(key_name(Provider::Anthropic, None).unwrap(), "VAC_ANTHROPIC_API_KEY");
		for n in ["VAC_OPENAI_API_KEY", "gemini_api_key", "VAC_XAI_API_KEY"] {
			assert!(key_name(Provider::Anthropic, Some(n)).is_err());
		}
		assert!(key_name(Provider::OpenAi, Some("anthropic_api_key")).is_err());
		let client = ResponsesClient::new(ResponsesClientConfig {
			api_key: "test-openai".into(),
			..Default::default()
		})
		.unwrap()
		.with_key(Provider::Xai, "test-xai".into())
		.with_key(Provider::Gemini, "test-google".into());
		let err = client
			.create(CreateResponseRequest {
				model: model.into(),
				..Default::default()
			})
			.await
			.unwrap_err();
		assert!(matches!(err, Error::Build(_)));
	}
}
