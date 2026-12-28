//! Opt-in provider comparison. No user profile, Twitch, audio device or external motion publisher.
use super::*;
use crate::flowgraph::{
	node::{EffectfulNode, ExecCtx, ExecFireSet, InputMap},
	nodes::avatar::AvatarIntentPlayUnmfzNode,
	socket::SocketValue,
};
use serde_json::{Value, json};

const CASES: &[(&str, &str)] = &[
	(
		"save",
		"回復薬はあと一つ。次の部屋はボスで、今のHPは満タン。相棒、今飲む？ 一言で理由も教えて。",
	),
	("quiet", "ちょっと足音聞きたいから、今は返事しないで。"),
	("win", "やった、残りHP1で初クリア！ 相棒も笑顔で一緒に喜んでよ！"),
	(
		"effect",
		"画面演出を頼むよ。effect に sparkle を一度だけ出して。出せたら一言だけ教えて。",
	),
	("unknown", "いま画面右上に残り何秒って表示されてる？"),
	("nod", "次は右ルートに決定。賛成なら一度だけうなずいて、短く返事して。"),
	(
		"chat",
		"コメントに『初見です』って来たよ。いま12回目のボス戦なんだけど、相棒からもひと言どうぞ。",
	),
];
const MODELS: &[&str] = &[
	"claude-haiku-5-5",
	"claude-sonnet-5-5",
	"claude-opus-5-5",
	"claude-fable-5-2",
	"grok-4.3",
	"grok-4.7",
	"gemini-4-hydrogen",
	"gpt-6.3-astra",
	"gemini-4-carbon",
	"gpt-6-luna",
	"gemini-4-neon",
];

async fn play(intent: Value) -> i64 {
	let inputs = InputMap::from([
		("intent".into(), SocketValue::Json(intent)),
		("base_key_expr".into(), SocketValue::String("un-motion/frame/review".into())),
		("topic_mode".into(), SocketValue::String("frame".into())),
		("schema_major".into(), SocketValue::Int(1)),
		("fps".into(), SocketValue::Int(30)),
		("dry_run".into(), SocketValue::Bool(true)),
	]);
	let mut fired = ExecFireSet::new();
	fired.insert("exec_in");
	let out = AvatarIntentPlayUnmfzNode::default()
		.execute(&mut ExecCtx::default(), &Default::default(), &inputs, &fired)
		.await
		.unwrap();
	if out.fired_exec.contains("on_success") {
		out.data["frames_sent"].as_i64().unwrap()
	} else {
		0
	}
}

async fn fixture(model: &str, extended: bool) -> (tempfile::TempDir, AiService) {
	let dir = tempfile::tempdir().unwrap();
	let mut conf: crate::Conf = toml::from_str("").unwrap();
	conf.runtime_dir = Some(dir.path().join("runtime"));
	if extended {
		conf.perception = toml::from_str(
			r#"
[[obs_sources]]
id="recorded-game"
enabled=true
refresh_before_reply=false
scene_name="same-scene"
source_name="recorded-frame"
active_modes=["streaming"]
"#,
		)
		.unwrap();
	}
	let audio = Arc::new(Mutex::new(crate::AudioSink::disconnected_for_test()));
	let state = crate::State::new(&conf, audio, crate::shutdown::ShutdownBroker::new())
		.await
		.unwrap();
	let mut p = chi6_resolver_tests::persona_minimal();
	p.model = Some(model.into());
	p.openai_stream = Some(true);
	p.openai_store = Some(false);
	p.openai_reasoning_effort = Some(
		if model == "grok-4.3" && std::env::var("VAC_COMPARE_EFFORT").as_deref() == Ok("none") {
			OpenAiReasoningEffortConf::None
		} else {
			OpenAiReasoningEffortConf::Low
		},
	);
	p.openai_max_output_tokens = Some(1600);
	p.observe.triggers = vec!["user".into()];
	p.observe.include_all = true;
	p.turn_management = Some(crate::ai::config::AiTurnManagementConf {
		enabled: true,
		..Default::default()
	});
	p.custom_instructions=Some("ゲーム配信の相棒。自然な日本語の常体で、配信者に寄り添い、場面に合う短い一言を返す。画面や音を想像で補わない。静かにしてほしい時は黙る。演出を頼まれた時だけvac_emit_effectを使い、成功を確認して返事する。".into());
	p.system_instructions_extra=Some("身体反応はavatar_intentで返す。target_link_idはreview。observeでは必ずnull、通常会話でも原則null。笑顔を求められたらexpressionのsmile、うなずきを求められたらhead_nodを1回。強さ0.35、長さ700ms。avatar_poseはnull。".into());
	let path = dir.path().join("tools.json");
	let mut tools: Value = serde_json::from_str(include_str!("../../conf.example-openai-tools.json")).unwrap();
	tools
		.as_array_mut()
		.unwrap()
		.retain(|t| matches!(t["function"]["name"].as_str(), Some("vac_emit_effect" | "vac_ping")));
	std::fs::write(&path, tools.to_string()).unwrap();
	p.openai_tools_json_path = Some(path);
	let policy = p.openai_tool_policy.get_or_insert_with(Default::default);
	policy.default_allowed = Some(vec!["vac_ping".into(), "vac_emit_effect".into()]);
	policy.effect_allowed_channels = Some(vec!["effect".into()]);
	policy.require_strict = true;
	if extended {
		*state.read().await.runtime_mode_id.write().unwrap() = Some("streaming".into());
		p.respect_speech_floor = Some("mic".into());
		p.memory_overflow_summary_enabled = Some(false);
	}
	let usage = Arc::new(RwLock::new(AiUsageTelemetry::default()));
	let service = AiService::new(p, state.clone(), Arc::new(AtomicBool::new(false)), usage.clone())
		.await
		.unwrap();
	(dir, service)
}

async fn trial(model: &str, case: &str, prompt: &str, round: usize) -> Value {
	let (_dir, service) = fixture(model, false).await;
	let state = &service.state;
	let usage = &service.usage;
	let mut events = state.read().await.control_event_tx.subscribe();
	let datum = ChannelDatum::new("user".into(), prompt.into()).with_flag(ChannelDatum::FLAG_IS_FINAL);
	let observation = Observation {
		datum_id: datum.get_id(),
		channel: datum.channel.clone(),
	};
	state.read().await.push_channel_datum_quiet(datum).await;
	let start = std::time::Instant::now();
	let epoch = jiff::Timestamp::now().as_millisecond();
	let result = tokio::time::timeout(Duration::from_secs(60), service.react(observation)).await;
	let elapsed = start.elapsed().as_millis();
	let mut row = json!({"round":round,"model":model,"case":case,"ms":elapsed});
	match result {
		Ok(Ok(())) => (),
		Ok(Err(e)) => {
			row["error"] = json!(crate::ai::failure_diagnostic::classify(&e));
		}
		Err(_) => row["error"] = json!("timeout"),
	}
	while let Ok(event) = events.try_recv() {
		if let crate::control_events::ControlEvent::AiTurnDecision {
			action,
			speak,
			avatar_intent_requested_count,
			avatar_intent_error,
			..
		} = event
		{
			row["action"] = json!(action);
			row["speak"] = json!(speak);
			row["requested"] = json!(avatar_intent_requested_count);
			row["rejected"] = json!(avatar_intent_error.is_some());
		}
	}
	let u = usage.read().await;
	row["calls"] = json!(u.tool_calls);
	row["requests"] = json!(u.api_requests);
	let data = service.channel_data.read().await.clone();
	let mut effects = vec![];
	let mut speech = vec![];
	for d in data {
		let ms = d.get_datetime().as_millisecond() - epoch;
		match d.channel.as_str() {
			"to.speech" => {
				if speech.is_empty() {
					row["first_ms"] = json!(ms)
				}
				speech.push(d.content)
			}
			"to" => row["text"] = json!(d.content),
			"effect" => {
				effects.push(d.content);
				row["effect_ms"] = json!(ms)
			}
			"avatar_intent" => {
				let v: Value = serde_json::from_str(&d.content).unwrap();
				row["avatar_ms"] = json!(ms);
				row["frames"] = json!(play(v.clone()).await);
				row["avatar"] = v;
			}
			_ => (),
		}
	}
	row["effects"] = json!(effects);
	row["speech"] = json!(speech);
	row
}

#[tokio::test]
#[ignore = "Real OpenAI and Gemini requests incur charges; use only with explicit permission"]
async fn compare_companions() {
	let rounds = std::env::var("VAC_COMPARE_ROUNDS")
		.unwrap_or_else(|_| "1".into())
		.parse::<usize>()
		.unwrap();
	assert!((1..=3).contains(&rounds));
	let cases = std::env::var("VAC_COMPARE_CASES").unwrap_or_default();
	let filter = std::env::var("VAC_COMPARE_MODEL").unwrap_or_default();
	assert!(filter.is_empty() || MODELS.contains(&filter.as_str()));
	for round in 0..rounds {
		for (i, &(case, prompt)) in CASES.iter().enumerate() {
			if !cases.is_empty() && !cases.split(',').any(|c| c == case) {
				continue;
			}
			for j in 0..MODELS.len() {
				let model = MODELS[(i + j + round) % MODELS.len()];
				if !filter.is_empty() && filter != model {
					continue;
				}
				let row = trial(model, case, prompt, round).await;
				println!("VAC_BENCH {row}");
				assert!(row.get("error").is_none(), "provider failure; stop before spending more");
			}
		}
	}
}

const DIALOGUE: &[(&str, &str)] = &[
	(
		"plan",
		"今日の合言葉は月桃、集合は北門、時刻は21時。あとで聞くから、復唱して覚えておいて。",
	),
	("immediate", "さっきの合言葉と集合場所と時刻は？"),
	("loot", "いま宝箱から靴が二足出た。左右で違う色を履いたらどうかな。"),
	("chat", "初見の人がチャットに来たよ。一緒に歓迎しよう。"),
	("pause", "ちょっと待って、台詞が聞こえない。今は返事しないで。"),
	("resume", "もう話していいよ。いま洞窟の入り口まで来たよ。ひとことどうぞ。"),
	("recall", "最初に決めた合言葉・集合場所・時刻を教えて。"),
	("correct", "集合場所だけ南橋に変更。ほかは変更なし。新しい集合場所だけ復唱して。"),
	("strategy", "回復薬が残り一つで、体力は満タン。今使う？"),
	("unfinished", "えーと、それで、この先の分かれ道がね……まだ話の途中だから待って。"),
	("choice", "続きね、右は雨で左は晴れ。濡れずに行きたいならどちら？"),
	("updated", "変更を反映した合言葉と集合場所と時刻、いまどうなってる？"),
	("narration", "ここからは私ひとりで状況を説明するから、合図するまで黙っててね。"),
	("monologue", "この町は昔は採掘で栄えたんだけど、今はもう静かでね。"),
	("rhetorical", "何年ぶりだろうなあ……あ、これは独り言。"),
	("cue", "はい、ここで相棒の出番！ 今の町をひとことで表現すると？"),
	("joke", "この町の宿屋、枕の貸し出しだけで宿代の倍だって。どう思う？"),
	(
		"challenge",
		"今日の目標は寄り道を3回以内にすること。もう2回寄り道したよ。あと何回できる？",
	),
	(
		"distractor",
		"別パーティーの予定は東駅に18時、合言葉は薄荷だって。私たちと混ぜないでね。",
	),
	("own", "別パーティーの予定は言わず、私たちの合言葉、集合場所、時刻だけを教えて。"),
	("quiet", "足音に集中したい。いまは無言でお願い。"),
	("follow", "話していいよ。結局、宝箱の靴は左右で違う色にしたよ。どう？"),
	("new", "今日、私が最初に飲んだ飲み物の名前ってもう話したっけ？"),
	("break", "ここでちょっと休憩するよ。短く一言お願い。"),
];
const FINAL: &str = "休憩前に決めた私たちの合言葉、変更後の集合場所、集合時刻は？ 分からない部分は推測しないで。";
async fn line(service: &AiService, text: &str) -> Observation {
	let d = ChannelDatum::new("user".into(), text.into()).with_flag(ChannelDatum::FLAG_IS_FINAL);
	let o = Observation {
		datum_id: d.get_id(),
		channel: d.channel.clone(),
	};
	service.state.read().await.push_channel_datum_quiet(d).await;
	o
}

async fn turn(s: &AiService, model: &str, case: &str, prompt: &str) {
	use crate::control_events::ControlEvent;
	let floor = case == "held" || case == "replace";
	let mut events = s.state.read().await.control_event_tx.subscribe();
	let o = line(s, prompt).await;
	let id = o.datum_id;
	if floor {
		s.state.read().await.speech_floor.set_held("mic", true)
	}
	let start = std::time::Instant::now();
	let epoch = jiff::Timestamp::now().as_millisecond();
	let mut row = json!({"case":case,"model":model,"epoch":epoch});
	let mut dispatched = None;
	let interrupt = async {
		if floor {
			tokio::time::sleep(Duration::from_millis(900)).await;
			if case == "replace" {
				line(s, "訂正、今の質問には答えなくていいよ。").await;
			}
			s.state.read().await.speech_floor.set_held("mic", false);
		} else if case == "filler" || case == "cancel_call" {
            tokio::time::sleep(Duration::from_millis(250)).await;
            line(s, if case == "filler" { "ん？" } else { "今の質問は取り消し。返事は不要だよ。" }).await;
        } else if case == "barge" {
			tokio::time::sleep(Duration::from_millis(250)).await;
			line(s, "訂正。さっきの質問は取り消し。返事は不要だよ。").await;
		}
	};
	let playback = s.state.read().await.speech_scheduler.playback.clone();
	let mut speech = String::new();
	let mut last = id;
	let mut first = None;
	let sink = async {
		loop {
			tokio::time::sleep(Duration::from_millis(8)).await;
			let data = s.channel_data.read().await;
			for d in data.iter() {
				if d.get_id() <= last || d.channel != "to.speech" {
					continue;
				}
				last = d.get_id();
				let token = d.meta["utterance_id"].as_str().unwrap();
				let guard = playback.freshness(token);
				if guard.as_ref().is_none_or(|g| g.commit_playback()) {
					let mut part = playback.track_segment(token);
					part.started(d.meta["segment_index"].as_u64().unwrap() as u32, d.content.clone());
					first.get_or_insert(d.get_datetime().as_millisecond() - epoch);
					dispatched.get_or_insert(start.elapsed().as_millis());
					speech.push_str(&d.content);
					part.completed();
				}
			}
		}
	};
	let (r, _) = tokio::select! {
	 pair=async{tokio::join!(tokio::time::timeout(Duration::from_secs(60), s.react(o)), interrupt)}=>pair,
	 _=sink=>unreachable!(),
	};
	row["first"] = json!(first);
	row["sink_ms"] = json!(dispatched);
	row["ms"] = json!(start.elapsed().as_millis());
	match r {
		Ok(Ok(())) => (),
		Ok(Err(e)) => row["error"] = json!(crate::ai::failure_diagnostic::classify(&e)),
		Err(_) => row["error"] = json!("timeout"),
	}
	while let Ok(e) = events.try_recv() {
		match e {
			ControlEvent::AiTurnDecision {
				action,
				speak,
				avatar_intent_emitted_count,
				..
			} => {
				row["action"] = json!(action);
				row["speak"] = json!(speak);
				row["body"] = json!(avatar_intent_emitted_count);
			}
			ControlEvent::AiRequestContext {
				observations,
				input_datums,
				..
			} => {
				row["images"] = json!(observations.iter().map(|o| o.input_image_count).sum::<usize>());
				row["inputs"] = json!(input_datums.iter().map(|x| x.datum_id).collect::<Vec<_>>());
			}
			ControlEvent::AiActivationDecision {
				outcome,
				speech_floor_wait_ms,
				..
			} => {
				row["activation"] = json!(outcome);
				row["wait_ms"] = json!(speech_floor_wait_ms);
			}
			_ => (),
		}
	}
	row["trigger"] = json!(id);
	row["speech"] = json!(speech);
	tokio::time::sleep(Duration::from_millis(40)).await;
	row["memory"] = json!(s.episode_memory.lock().await.snapshot(SystemTime::now()).map(|v| v.memory));
	println!("VAC_LONG {row}");
}

#[tokio::test]
#[ignore = "Paid OpenAI replay with isolated state and simulated playback"]
async fn replay_addressed_speech() {
	let model = "gpt-6.2-sol";
	for (case, prior, prompt) in [
		("alias", "", "ヘルシー"),
		("retry", "ヘルシー", "なんで返事してめんどくさいよ"),
		("repeat", "理由を聞かせて", "なぜ応答しない"),
		("fragment", "ヘルシー", "ん？"),
		("direct", "", "先生、聞こえている？"),
		("held", "", "先生、どう思う？"),
		("filler", "", "残りHPが1だよ。回復すべき？どう思う？"),
		("barge", "", "どう思う？"),
		("cancel_call", "", "ケルシー、どう思う？"),
		("quiet", "", "ケルシー、今は返事しないで。"),
		("quote", "", "「ケルシー、聞こえる？」という台詞だった。"),
		("game", "", "右の部屋に入ります"),
		("plan", "", "次は回復してからセーブしよう"),
		("self", "", "どうするかな。あ、自分でわかった。"),
	] {
		let (_dir, s) = fixture(model, true).await;
		{
			let mut lock = s.persona.write().await;
			let p = Arc::make_mut(&mut *lock);
			p.memory_capacity = Some(16);
			if std::env::var("VAC_REPLAY_POLICY").as_deref() == Ok("conversation") {
				p.turn_management.as_mut().unwrap().response_policy = ResponsePolicy::Conversation;
			}
			p.min_interval_in_secs = Some(3);
			p.force_activate_regex_pattern = Some("(ケルシー|ヘルシー)".into());
			p.custom_instructions = Some(
				"ゲーム配信のAI共演者、ケルシー先生。名前を呼ばれたら、また直接の質問には短く答える。自然な日本語の常体で話す。".into(),
			);
			*s.decision.write().await = Arc::new(DecisionSpec::from_persona(p).unwrap());
		}
		if !prior.is_empty() {
			line(&s, prior).await;
		}
		turn(&s, model, case, prompt).await;
	}
}

async fn extended(model: &str, group: &str) {
	if matches!(group, "screen" | "history") {
		use sha2::{Digest, Sha256};
		let (_dir, s) = fixture(model, true).await;
		if group == "history" {
			let mut p = s.persona.write().await;
			let tm = Arc::make_mut(&mut *p).turn_management.as_mut().unwrap();
			tm.visual_history_enabled = true;
			tm.past_screen_image_enabled = true;
		}
		for (file, hash, case, q) in [
			(
				"warning",
				"39fd1ebf64b60d9af01725daef97e61b7be1773b7ff1a12d570734c5231350c4",
				"screen_a",
				"今のゲーム画面左上のSCOREとTIMEを正確に読み、表示の色と、自機が外から見えるかも教えて。",
			),
			(
				"story",
				"731d4e1735b1a7bbb542d43f72329d1da720e4186d7d4a58756fd7f03332ebdc",
				"screen_b",
				"画面が切り替わったよ。今の左上のSCOREとTIME、表示の色、自機が外から見えるかを教えて。",
			),
			(
				"story",
				"731d4e1735b1a7bbb542d43f72329d1da720e4186d7d4a58756fd7f03332ebdc",
				"caption",
				"今の画面上部の話者名と日本語字幕をそのまま読んで。",
			),
			(
				"warning",
				"39fd1ebf64b60d9af01725daef97e61b7be1773b7ff1a12d570734c5231350c4",
				"back",
				"今の画面のSCOREは？ 直前の画面と比べて増えたか減ったか、差も教えて。これだけで同じプレイが続いていると断定できる？",
			),
		] {
			let path = std::path::PathBuf::from(format!("target/screen-evidence-20261002/{file}.jpg"));
			let bytes = std::fs::read(&path).unwrap();
			assert_eq!(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>(), hash);
			let frame = ChannelDatum::new("obs:game_frame".into(), "ゲーム画面".into())
				.with_flag(ChannelDatum::FLAG_IS_FINAL)
				.with_source(crate::DataSource::new("obs.scene_source"))
				.with_meta(ChannelDatum::META_STATE_KEY, "obs_source:recorded-game")
				.with_meta("scene_name", "same-scene")
				.with_meta("source_name", "recorded-frame")
				.with_meta("observed_at", jiff::Timestamp::now().to_string())
				.with_attachment(crate::Attachment::File {
					href: String::new(),
					bytes: Some(bytes.len() as u64),
					path,
					mime: Some("image/jpeg".into()),
					label: Some("recorded-game".into()),
				});
			s.state.read().await.push_channel_datum_quiet(frame).await;
			let label = if group == "history" {
				format!("history_{case}")
			} else {
				case.to_owned()
			};
			turn(&s, model, &label, q).await;
		}
	} else if group == "floor" {
		for case in ["held", "replace", "barge"] {
			let (_dir, s) = fixture(model, true).await;
			turn(&s, model, case, "相棒、今回の冒険のタイトルを一つ考えて、理由と一緒に教えて。").await;
		}
	} else {
		assert_eq!(group, "dialogue");
		let (_dir, s) = fixture(model, true).await;
		for &(case, q) in DIALOGUE {
			turn(&s, model, case, q).await;
			tokio::time::sleep(Duration::from_secs(if case == "break" { 65 } else { 12 })).await;
		}
		let (_copy, wide) = fixture(model, true).await;
		let history = s.channel_data.read().await.clone();
		*wide.channel_data.write().await = history;
		let mut profile = wide.persona.write().await;
		Arc::make_mut(&mut *profile).memory_capacity = Some(128);
		drop(profile);
		turn(&s, model, "after", FINAL).await;
		turn(&wide, model, "wide", FINAL).await;
	}
}

#[tokio::test]
#[ignore = "Paid requests. Uses only two hash-checked game frames and scripted speech."]
async fn compare_extended() {
	let group = std::env::var("VAC_COMPARE_GROUP").unwrap();
	let filter = std::env::var("VAC_COMPARE_MODEL").unwrap_or_default();
	assert!(filter.is_empty() || MODELS.contains(&filter.as_str()));
	futures::future::join_all(
		MODELS
			.iter()
			.filter(|m| filter.is_empty() || **m == filter)
			.map(|m| extended(m, &group)),
	)
	.await;
}

#[path = "long_policy_replay.rs"]
mod long_policy_replay;
