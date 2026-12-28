//! Opt-in, timed comparison using an explicitly selected persona and synthetic utterances.
//! No profile writes or audible output. Optional loopback-only UNA test fixture.
use super::*;
use crate::control_events::ControlEvent;
use std::collections::VecDeque;
use tokio::time::{Instant, sleep_until};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Paid OpenAI calls using the specified persona instructions. Run alone."]
async fn compare_live_policies() {
	let path = std::env::var("VAC_REPLAY_CONFIG").unwrap();
	let id = std::env::var("VAC_REPLAY_PERSONA").unwrap();
	let file = std::fs::read_to_string(path).unwrap();
	let value: toml::Value = toml::from_str(file.trim_start_matches(char::from_u32(0xfeff).unwrap()))
		.ok()
		.expect("invalid profile");
	let raw = value["ai"]["personas"]
		.as_array()
		.unwrap()
		.iter()
		.find(|v| v["id"].as_str() == Some(id.as_str()))
		.unwrap();
	let src: AiPersonaConf = raw.clone().try_into().ok().expect("invalid persona");
	assert_eq!(src.model.as_deref(), Some("gpt-6.2-sol"));
	let mut p = chi6_resolver_tests::persona_minimal();
	p.model = src.model;
	p.id = src.id;
	p.display_name = src.display_name;
	p.custom_instructions = src.custom_instructions;
	p.system_instructions_extra = src.system_instructions_extra;
	p.persona_anchor = src.persona_anchor;
	p.openai_few_shot = src.openai_few_shot;
	p.force_activate_regex_pattern = src.force_activate_regex_pattern;
	p.ignore_regex_pattern = src.ignore_regex_pattern;
	p.openai_reasoning_effort = src.openai_reasoning_effort;
	p.openai_max_output_tokens = src.openai_max_output_tokens;
	p.openai_store = Some(false);
	p.openai_stream = Some(true);
	p.memory_capacity = match std::env::var("VAC_REPLAY_MEMORY_CAPACITY") {
		Ok(v) => Some(v.parse().expect("invalid replay memory capacity")),
		Err(std::env::VarError::NotPresent) => src.memory_capacity,
		Err(e) => panic!("{e}"),
	};
	p.memory_budget_approx_tokens = src.memory_budget_approx_tokens;
	p.memory_overflow_summary_enabled = Some(std::env::var("VAC_REPLAY_SUMMARY").as_deref() == Ok("1"));
	p.memory_budget_chars_per_approx_token = src.memory_budget_chars_per_approx_token;
	p.memory_overflow_summary_max_output_tokens = Some(512);
	p.memory_overflow_summary_cooldown_secs = Some(60);
	if let Ok(path) = std::env::var("VAC_REPLAY_SEED") {
		assert!(std::path::Path::new(&path).is_file());
	}
	p.min_interval_in_secs = src.min_interval_in_secs;
	p.assistant_max_sentences = src.assistant_max_sentences;
	p.turn_management = src.turn_management;
	p.observation_buffer = src.observation_buffer;
	p.observe = src.observe;
	p.channel_utterance = Some("ai".into());
	p.respect_speech_floor = Some("mic".into());
	let script: Vec<(u64, String)> =
		serde_json::from_str(&std::fs::read_to_string(std::env::var("VAC_REPLAY_SCRIPT").unwrap()).unwrap()).unwrap();
	assert!(!script.is_empty() && script.len() <= 120 && script.windows(2).all(|w| w[0].0 < w[1].0));
	if let Ok(voice) = std::env::var("VAC_REPLAY_MUTED_COEIROINK_VOICE") {
		run_policy(
			p,
			ResponsePolicy::Active,
			&script,
			Instant::now() + Duration::from_secs(3),
			Some(voice),
		)
		.await;
		return;
	}
	let start = Instant::now() + Duration::from_secs(2);
	tokio::join!(
		run_policy(p.clone(), ResponsePolicy::Conversation, &script, start, None),
		run_policy(p, ResponsePolicy::Active, &script, start, None)
	);
}

async fn run_policy(mut p: AiPersonaConf, policy: ResponsePolicy, script: &[(u64, String)], start: Instant, voice: Option<String>) {
	use crate::flowgraph::tts::{driver::TtsRequest, drivers::coeiroink::CoeiroinkDriver};
	use crate::speech_scheduler::{SpeechLane, SpeechLifecycleObserver, SpeechQueuePolicy};
	let mut tasks = Vec::new();
	let tm = p.turn_management.as_mut().unwrap();
	assert!(tm.enabled);
	tm.response_policy = policy;
	tm.expressive_gestures = std::env::var("VAC_REPLAY_EXPRESSIVE").as_deref() == Ok("1");
	tm.concise_turns = std::env::var("VAC_REPLAY_CONCISE").as_deref() == Ok("1");
	let dir = tempfile::tempdir().unwrap();
	let mut conf: crate::Conf = toml::from_str("").unwrap();
	conf.runtime_dir = Some(dir.path().join("runtime"));
	let capture = std::env::var_os("VAC_REPLAY_UNA_DIR").map(std::path::PathBuf::from);
	let mut lip = None;
	if let Some(path) = &capture {
		assert!(voice.is_some() && path.is_absolute() && !path.join("ready").exists());
		let fixture: Value = serde_json::from_slice(&std::fs::read(path.join("fixture.json")).unwrap()).unwrap();
		let id = fixture["id"].as_str().unwrap().to_owned();
		let mut avatar = crate::conf::UnAvatarIntegrationConf::default();
		avatar.links.insert(id.clone(), crate::conf::AvatarLinkSpec {
			expression_bindings: serde_json::from_value(fixture["bindings"].clone()).unwrap(),
			blink_suppressed_expressions: serde_json::from_value(fixture["blink"].clone()).unwrap(),
			..Default::default()
		});
		conf.un_avatar = Some(avatar);
		conf.unmfz = Some(crate::unmfz_transport::UnmfzTransportConf {
			listen: crate::unmfz_transport::UnmfzListenConf {
				enabled: true, ip: std::net::Ipv4Addr::LOCALHOST.into(), port: 46405
			},
			..Default::default()
		});
		lip = Some(crate::avatar_motion::AvatarMotionConfig {
			base_key_expr: "vac-probe/actor".into(), expression: "JawOpen".into(),
			target_link_id: id, gain: 1.0,
		});
	}
	let frame_path = std::env::var_os("VAC_REPLAY_GAME_JPEG").map(std::path::PathBuf::from);
	if frame_path.is_some() {
		p.observe.include_additional.push("obs:game_frame".to_owned());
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
	let audio = if voice.is_some() {
		let sink = crate::AudioSink::open_default().expect("audio output");
		sink.player.set_volume(0.0);
		sink
	} else {
		crate::AudioSink::disconnected_for_test()
	};
	let audio = Arc::new(Mutex::new(audio));
	let state = crate::State::new(&conf, audio, crate::shutdown::ShutdownBroker::new())
		.await
		.unwrap();
	if frame_path.is_some() {
		*state.read().await.runtime_mode_id.write().unwrap() = Some("streaming".into());
	}
	let start = if let Some(path) = &capture {
		state.read().await.avatar_motion.prepare(lip.clone().unwrap()).unwrap();
		std::fs::write(path.join("ready"), b"").unwrap();
		tokio::time::timeout(Duration::from_secs(210), async {
			while !path.join("go").exists() { tokio::time::sleep(Duration::from_millis(20)).await; }
		}).await.unwrap();
		let now = Instant::now();
		println!("EPOCH {}", jiff::Timestamp::now().as_millisecond());
		now
	} else { start };
	let mut image_requests = 0;
	let s = AiService::new(
		p,
		state.clone(),
		Arc::new(AtomicBool::new(false)),
		Arc::new(RwLock::new(AiUsageTelemetry::default())),
	)
	.await
	.unwrap();
	if let Ok(path) = std::env::var("VAC_REPLAY_SEED") {
		let history: Vec<String> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
		for entry in history {
			line(&s, &entry).await;
		}
	}
	let mut events = state.read().await.control_event_tx.subscribe();
	let scheduler = state.read().await.speech_scheduler.clone();
	let floor = state.read().await.speech_floor.clone();
	let lifecycle = state.read().await.control_event_tx.clone();
	let playback = state.read().await.speech_scheduler.playback.clone();
	let (tx, rx) = tokio::sync::broadcast::channel(64);
	let worker = tokio::spawn(s.clone().run(rx));
	let emit = |item: Value| println!("POLICY {}", json!([policy, start.elapsed().as_millis(), item]));
	let mut held = false;
	let mut last = 0;
	let mut queue = VecDeque::new();
	let mut index = 0;
	let mut tick = tokio::time::interval(Duration::from_millis(10));
	let end = start + Duration::from_millis(script.last().unwrap().0 + 18000);
	loop {
		tokio::select! {
			_=sleep_until(end)=>break,
			_=sleep_until(start+Duration::from_millis(script.get(index).map_or(3600000,|x|x.0))),if index<script.len()=>{
				let text=&script[index].1;
				if text=="+" || text=="-" {
					held=text=="+";
					state.read().await.speech_floor.set_held("mic",held);
					emit(json!(["floor",held]));
				} else {
					if let Some(path)=frame_path.as_ref().filter(|_|text.contains("画面")) {
						let frame=ChannelDatum::new("obs:game_frame".into(),"ゲーム画面".into())
						.with_flag(ChannelDatum::FLAG_IS_FINAL)
						.with_source(crate::DataSource::new("obs.scene_source"))
						.with_meta(ChannelDatum::META_STATE_KEY,"obs_source:recorded-game")
						.with_meta("scene_name","same-scene")
						.with_meta("source_name","recorded-frame")
						.with_meta("observed_at",jiff::Timestamp::now().to_string())
						.with_attachment(crate::Attachment::File{href:String::new(),bytes:Some(path.metadata().unwrap().len()),path:path.clone(),mime:Some("image/jpeg".into()),label:Some("recorded-game".into())});
						state.read().await.push_channel_datum_quiet(frame).await;
					}
					let obs=line(&s,text).await;
					emit(json!(["input",index,obs.datum_id]));
					tx.send(obs).unwrap();
				}
				index+=1;
			}
			event=events.recv()=>match event.unwrap() {
				ControlEvent::TtsLifecycle{node_id,phase,played,error,..}=>emit(json!(["audio",node_id,format!("{phase:?}"),played,error.is_some()])),
				ControlEvent::AiActivationDecision{observation_datum_id:id,outcome,speech_floor_wait_ms,..}=>emit(json!(["activation",id,outcome,speech_floor_wait_ms])),
				ControlEvent::AiRequestContext{observation_datum_id:id,model,input_datums,observations,..}=> {
					let images = observations.iter().map(|o| o.input_image_count).sum::<usize>();
					image_requests += usize::from(images > 0);
					emit(json!(["request",id,model,input_datums.len(),images]));
				},
				ControlEvent::AiReactionFailure{observation_datum_id:id,stage,category,..}=>emit(json!(["error",id,stage,category])),
				ControlEvent::AiTurnDecision{observation_datum_id:id,action,speak,episode_turn_count,avatar_intent_requested_count,avatar_intent_emitted_count,avatar_pose_emitted,..}=>emit(json!(["decision",id,action,speak,episode_turn_count,avatar_intent_requested_count,avatar_intent_emitted_count,avatar_pose_emitted])),
				_=>()
			},
			_=tick.tick()=>{
				let data=s.channel_data.read().await;
				for d in data.iter() {
					if d.get_id()<=last { continue; }
					if d.channel=="avatar_intent" {
						let intent:Value=serde_json::from_str(&d.content).unwrap();
						let kinds:Vec<_>=intent["intents"].as_array().into_iter().flatten().map(|i| i["kind"].clone()).collect();
						if capture.is_some() {
							assert_eq!(intent["target_link_id"].as_str(), Some(lip.as_ref().unwrap().target_link_id.as_str()));
							emit(json!(["motion",intent["intents"]]));
							let inputs = InputMap::from([
								("intent".into(), SocketValue::Json(intent)),
								("base_key_expr".into(), SocketValue::String("vac-probe/actor".into())),
								("topic_mode".into(), SocketValue::String("frame".into())),
								("schema_major".into(), SocketValue::Int(1)),
								("fps".into(), SocketValue::Int(30)),
								("dry_run".into(), SocketValue::Bool(false)),
							]);
							let mut fired = ExecFireSet::new();
							fired.insert("exec_in");
							let mut ctx = ExecCtx::default();
							ctx.state_handle = Some(Arc::downgrade(&state));
							tasks.push(tokio::spawn(async move {
								let out = AvatarIntentPlayUnmfzNode::default().execute(&mut ctx, &Default::default(), &inputs, &fired).await.unwrap();
								assert!(out.fired_exec.contains("on_success"));
								true
							}));
							last=d.get_id();
							continue;
						}
						let frames=play(intent).await;
						emit(json!(["avatar",d.get_id(),frames,kinds]));
						last=d.get_id();
						continue;
					}
					if d.channel!="ai.speech" {continue;}
					last=d.get_id();
					let token=d.meta["utterance_id"].as_str().unwrap().to_owned();
					let guard=playback.freshness(&token).expect("untracked output");
					emit(json!(["ready",guard.observation_origin().1,held]));
					if let Some(voice)=voice.clone(){
						let segment=d.meta["segment_index"].as_u64().unwrap() as u32;
						let key=format!("{}-{segment}",guard.observation_origin().1);
						let text=d.content.clone();
						emit(json!(["segment",key,text]));
						let lane=SpeechLane::Assistant;
						let save_path = capture.as_ref().map(|p| p.join(format!("{key}.wav")).to_string_lossy().into_owned()).unwrap_or_default();
						let motion = lip.clone();
						let observer=SpeechLifecycleObserver::new(lifecycle.clone(),key,token.clone(),"coeiroink".into(),voice.clone(),lane,text.chars().count());
						let scheduler=scheduler.clone();
						let floor=floor.clone();
						tasks.push(tokio::spawn(async move {
							scheduler.speak_with_floor(lane,token,segment,SpeechQueuePolicy::for_lane(lane),Arc::new(CoeiroinkDriver),
							TtsRequest{text,voice,speed:1.15,pitch:0.0,volume:1.0,endpoint:"http://127.0.0.1:50032".into(),save_path,extra:Default::default()},
							motion,Some(observer),Some((floor,"mic".into()))).await.is_ok()
						}));
						continue;
					}
					queue.push_back((token,guard,d.meta["segment_index"].as_u64().unwrap() as u32,d.content.clone()));
				}
				drop(data);
				while !held && !queue.is_empty() {
					let (token,guard,part_index,text)=queue.pop_front().unwrap();
					if guard.commit_playback() {
						let mut part=playback.track_segment(&token);
						emit(json!(["sink",guard.observation_origin().1,text,held]));
						part.started(part_index,text);
						part.completed();
					}
				}
			}
		}
	}
	drop(tx);
	for task in tasks {
		tokio::time::timeout(Duration::from_secs(10), task).await.unwrap().unwrap();
	}
	tokio::time::timeout(Duration::from_secs(35), worker).await.unwrap().unwrap();
	assert_eq!(index, script.len());
	if frame_path.is_some() && script.iter().any(|(_, text)| text.contains("画面")) {
		assert!(image_requests > 0, "no recorded images reached a model request");
	}
	assert!(!held && queue.is_empty());
	let usage = s.usage.read().await;
	emit(json!([
		"usage",
		usage.api_requests,
		usage.input_tokens,
		usage.cached_tokens,
		usage.output_tokens
	]));
}
