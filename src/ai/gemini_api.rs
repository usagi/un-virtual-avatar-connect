//! Gemini Interactions API. Keep the conversation locally and replay signed thoughts for tool turns.
use super::openai_responses::{ResponsesClientError as Error, client::Events, types::*};
use eventsource_stream::Eventsource;
use futures::StreamExt;
use serde_json::{Value, json};

fn invalid() -> Error {
	Error::Encode("Gemini の入力形式またはツール指定に対応していません".into())
}
fn bad_stream() -> Error {
	Error::Transport("Gemini の応答が不完全です".into())
}
fn text(s: &str) -> Value {
	json!({"type":"text","text":s})
}
fn build(r: &CreateResponseRequest) -> Result<Value, Error> {
	let mut input = Vec::new();
	let mut system: Vec<_> = r.instructions.iter().map(String::as_str).collect();
	let mut names = std::collections::HashMap::new();
	for item in &r.input {
		input.push(match item {
			InputItem::Message { role, content } => {
				let parts = match content {
					InputContent::Text(s) => vec![text(s)],
					InputContent::Parts(p) => p
						.iter()
						.map(|part| {
							Ok(match part {
								InputContentPart::InputText { text: s, .. } => text(s),
								InputContentPart::InputImage { image_url, .. } => {
									let (mime, data) = image_url
										.strip_prefix("data:")
										.and_then(|s| s.split_once(";base64,"))
										.filter(|(m, _)| m.starts_with("image/"))
										.ok_or_else(invalid)?;
									json!({"type":"image","mime_type":mime,"data":data})
								}
							})
						})
						.collect::<Result<Vec<_>, Error>>()?,
				};
				let kind = match role.as_str() {
					"user" => "user_input",
					"assistant" => "model_output",
					"system" | "developer" => {
						match content {
							InputContent::Text(s) => system.push(s),
							InputContent::Parts(ps) => {
								for part in ps {
									let InputContentPart::InputText { text, .. } = part else {
										return Err(invalid());
									};
									system.push(text)
								}
							}
						}
						continue;
					}
					_ => return Err(invalid()),
				};
				json!({"type":kind,"content":parts})
			}
			InputItem::Reasoning {
				encrypted_content: Some(s),
				id,
				..
			} if id.starts_with("gemini-") => json!({"type":"thought","signature":s}),
			InputItem::FunctionCall { call_id, name, arguments } => {
				names.insert(call_id, name);
				let args: Value = serde_json::from_str(arguments).map_err(|_| invalid())?;
				json!({"type":"function_call","id":call_id,"name":name,"arguments":args})
			}
			InputItem::FunctionCallOutput { call_id, output } => {
				let name = names.get(call_id).ok_or_else(invalid)?;
				json!({"type":"function_result","call_id":call_id,"name":name,"result":[text(output)]})
			}
			_ => return Err(invalid()),
		});
	}
	let level = r.reasoning.as_ref().and_then(|x| x.effort).unwrap_or(ReasoningEffort::Low);
	if !super::model_policy::reasoning_effort_supported(&r.model, level) {
		return Err(invalid());
	}
	let mut cfg = json!({"thinking_level":level});
	if let Some(n) = r.max_output_tokens {
		cfg["max_output_tokens"] = json!(n)
	}
	let mut body = json!({"model":r.model,"input":input,"stream":true,"store":false});
	if !system.is_empty() {
		body["system_instruction"] = json!(system.join("\n\n"))
	}
	if matches!(r.text.as_ref().and_then(|t| t.format.as_ref()), Some(TextFormat::JsonObject)) {
		body["response_format"] = json!({"type":"text","mime_type":"application/json"});
	} else if let Some(TextFormat::JsonSchema { schema, .. }) = r.text.as_ref().and_then(|t| t.format.as_ref()) {
		body["response_format"] = json!({"type":"text","mime_type":"application/json","schema":schema});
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
				parameters,
				description,
				..
			} = tool
			else {
				return Err(invalid());
			};
			match &r.tool_choice {
				Some(ToolChoice::Allowed(a)) if !a.tools.iter().any(|t| t.kind == "function" && t.name.as_ref() == Some(name)) => continue,
				Some(ToolChoice::Named(NamedToolChoice::Function { name: n })) if n != name => continue,
				_ => (),
			}
			tools.push(json!({"type":"function","name":name,"description":description.as_deref().unwrap_or(name),"parameters":parameters}));
		}
	}
	if mode == ToolChoiceMode::Required {
		if tools.is_empty() {
			return Err(invalid());
		}
		cfg["tool_choice"] = json!({"allowed_tools":{"mode":"any","tools":tools.iter().map(|t|&t["name"]).collect::<Vec<_>>()}});
	}
	if !tools.is_empty() {
		body["tools"] = json!(tools)
	}
	body["generation_config"] = cfg;
	Ok(body)
}

#[derive(Default)]
struct Decoder {
	steps: std::collections::BTreeMap<u32, (Value, String)>,
	output: Vec<OutputItem>,
	text: String,
	done: bool,
}
impl Decoder {
	fn decode(&mut self, v: Value) -> Result<Option<StreamEvent>, Error> {
		let index = v["index"].as_u64().unwrap_or_default() as u32;
		match v["event_type"].as_str() {
			Some("step.start") => {
				self.steps.insert(index, (v["step"].clone(), String::new()));
			}
			Some("step.delta") => {
				let (step, args) = self.steps.get_mut(&index).ok_or_else(bad_stream)?;
				let d = &v["delta"];
				match d["type"].as_str() {
					Some("thought_signature") => step["signature"] = d["signature"].clone(),
					Some("arguments_delta") => args.push_str(d["arguments"].as_str().ok_or_else(bad_stream)?),
					Some("text") if step["type"] == "model_output" => {
						let delta = d["text"].as_str().ok_or_else(bad_stream)?.to_owned();
						self.text.push_str(&delta);
						return Ok(Some(StreamEvent::OutputTextDelta {
							item_id: format!("gemini-{index}"),
							output_index: index,
							content_index: 0,
							delta,
						}));
					}
					_ => (),
				}
			}
			Some("step.stop") => {
				let (s, args) = self.steps.remove(&index).ok_or_else(bad_stream)?;
				match s["type"].as_str() {
					Some("thought") => {
						if let Some(sig) = s["signature"].as_str() {
							self.output.push(OutputItem::Reasoning {
								id: format!("gemini-{index}"),
								status: None,
								summary: None,
								encrypted_content: Some(sig.into()),
							})
						}
					}
					Some("function_call") => {
						let id = s["id"].as_str().ok_or_else(bad_stream)?.to_owned();
						let arguments = if args.is_empty() {
							s["arguments"].clone()
						} else {
							serde_json::from_str(&args).map_err(|_| bad_stream())?
						};
						if !arguments.is_object() {
							return Err(bad_stream());
						}
						self.output.push(OutputItem::FunctionCall {
							id: id.clone(),
							call_id: id,
							status: None,
							name: s["name"].as_str().ok_or_else(bad_stream)?.into(),
							arguments: arguments.to_string(),
						})
					}
					_ => (),
				}
			}
			Some("interaction.completed") => {
				let i = &v["interaction"];
				if !self.steps.is_empty() || !matches!(i["status"].as_str(), Some("completed" | "requires_action")) {
					return Err(bad_stream());
				}
				let n = |k: &str| i["usage"][k].as_u64().unwrap_or_default() as u32;
				self.done = true;
				let response = Response {
					// With store=false Google can omit the interaction ID.
					id: i["id"].as_str().unwrap_or_default().into(),
					model: i["model"].as_str().map(String::from),
					status: Some(ResponseStatus::Completed),
					output: std::mem::take(&mut self.output),
					output_text: Some(std::mem::take(&mut self.text)),
					usage: Some(Usage {
						input_tokens: n("total_input_tokens"),
						output_tokens: n("total_output_tokens").saturating_add(n("total_thought_tokens")),
						total_tokens: n("total_tokens"),
						..Default::default()
					}),
					..Default::default()
				};
				return Ok(Some(StreamEvent::Completed { response }));
			}
			Some("error" | "interaction.failed") => return Err(bad_stream()),
			_ => (),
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
			"Gemini APIキーが未設定です。VAC_GEMINI_API_KEY を確認してください".into(),
		));
	}
	let mut header =
		reqwest::header::HeaderValue::from_str(key.trim()).map_err(|_| Error::Build("Gemini APIキーの形式が不正です".into()))?;
	header.set_sensitive(true);
	let response = http
		.post("https://generativelanguage.googleapis.com/v1beta/interactions")
		.header("x-goog-api-key", header)
		.header("Api-Revision", "2026-05-20")
		.header("Content-Type", "application/json")
		.header("Accept", "text/event-stream")
		.body(build(&request)?.to_string())
		.send()
		.await
		.map_err(|e| Error::Transport(e.without_url().to_string()))?;
	let status = response.status();
	if !status.is_success() {
		let hint = match status.as_u16() {
			402 => "AI Studioで前払い残高を確認してください。特典クレジットの利用にも前払い残高が必要です",
			429 => "キーのプロジェクトの請求階層・利用上限を AI Studio で確認してください",
			503 => "混雑しています。時間をおいて再試行してください",
			401 | 403 => "キーとプロジェクトの権限を確認してください",
			_ => "モデルとリクエスト設定を確認してください",
		};
		return Err(Error::Api {
			status: status.as_u16(),
			body: format!("Gemini {hint}"),
		});
	}
	let events = response.bytes_stream().eventsource().boxed();
	Ok(
		futures::stream::try_unfold((events, Decoder::default()), |(mut events, mut state)| async move {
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
	fn signed_tool_stream() {
		let mut d = Decoder::default();
		for event in [
			json!({"event_type":"step.start","index":0,"step":{"type":"thought"}}),
			json!({"event_type":"step.delta","index":0,"delta":{"type":"thought_signature","signature":"opaque"}}),
			json!({"event_type":"step.stop","index":0}),
			json!({"event_type":"step.start","index":1,"step":{"type":"function_call","name":"foo","id":"call","arguments":{}}}),
			json!({"event_type":"step.delta","index":1,"delta":{"type":"arguments_delta","arguments":"{\"n\":"}}),
			json!({"event_type":"step.delta","index":1,"delta":{"type":"arguments_delta","arguments":"1}"}}),
			json!({"event_type":"step.stop","index":1}),
		] {
			assert!(d.decode(event).unwrap().is_none())
		}
		let Some(StreamEvent::Completed { response }) = d
			.decode(json!({"event_type":"interaction.completed","interaction":{"status":"requires_action"}}))
			.unwrap()
		else {
			panic!()
		};
		assert!(
			matches!(&response.output[..],[OutputItem::Reasoning{encrypted_content:Some(s),..},OutputItem::FunctionCall{arguments,..}] if s=="opaque" && arguments=="{\"n\":1}")
		);
	}
	#[tokio::test]
	#[ignore = "Uses the Gemini API and may incur charges"]
	async fn live_structured_response() {
		use crate::ai::openai_responses::ResponsesClient;
		let client = ResponsesClient::new(Default::default())
			.unwrap()
			.with_key(super::super::Provider::Gemini, std::env::var("VAC_GEMINI_API_KEY").unwrap());
		for model in ["gemini-4-carbon", "gemini-4-neon", "gemini-4-hydrogen"] {
			let request = CreateResponseRequest {
				model: model.into(),
				input: vec![InputItem::Message {
					role: "user".into(),
					content: InputContent::Text("Return status OK".into()),
				}],
				text: Some(TextConfig {
					format: Some(TextFormat::JsonSchema {
						name: "test".into(),
						schema: json!({"type":"object","properties":{"status":{"type":"string","enum":["OK"]}},"required":["status"]}),
						strict: Some(true),
						description: None,
					}),
				}),
				..Default::default()
			};
			let res = client.create(request).await.unwrap_or_else(|err| panic!("{model}: {err}"));
			assert_eq!(res.model.as_deref(), Some(model));
			assert_eq!(serde_json::from_str::<Value>(&res.output_text.unwrap()).unwrap()["status"], "OK");
		}
	}
}
