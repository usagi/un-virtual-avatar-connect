//! Opt-in device probe. Uses saved synthesized WAVs, with the player muted.
use super::*;
use async_trait::async_trait;

struct SavedWav(Vec<u8>, Option<String>);

impl SavedWav {
	fn contacts(&self) -> Option<un_motion_lipsync::LipTrack> {
		let mut seq = Vec::new();
		for row in self.1.as_ref()?.lines() {
			let (ph, end) = row.split_once(' ').unwrap();
			seq.push((ph, end.parse::<u64>().unwrap()));
		}
		let end = seq.last().unwrap().1;
		Some(un_motion_lipsync::LipTrack::from_japanese(seq, end).unwrap())
	}
}

#[async_trait]
impl TtsDriver for SavedWav {
	fn name(&self) -> &'static str {
		"saved-wav-probe"
	}
	async fn synthesize(&self, _: &TtsRequest) -> Result<TtsSynthesis, TtsError> {
		Ok(TtsSynthesis::Wav(self.0.clone()))
	}
	async fn synthesize_with_lips(&self, req: &TtsRequest) -> Result<(TtsSynthesis, Option<un_motion_lipsync::LipTrack>), TtsError> {
		Ok((self.synthesize(req).await?, self.contacts()))
	}
}

#[tokio::test]
#[ignore = "requires VAC_SEGMENT_AUDIO_DIR, saved A/B WAVs, and an audio device; output is muted"]
async fn saved_segments_yield_at_boundary_on_same_human_onset() {
	let root = std::path::PathBuf::from(std::env::var_os("VAC_SEGMENT_AUDIO_DIR").expect("fixture directory"));
	let release_offset: f64 = std::env::var("VAC_PROBE_RELEASE_SECONDS").unwrap_or_else(|_| "6.0".into()).parse().unwrap();
	assert!(release_offset > 0.5 && release_offset <= 6.0);
	let mut reports = Vec::new();
	for variant in ["A", "B"] {
		let sink = crate::AudioSink::open_default().expect("audio device required for this opt-in probe");
		sink.player.set_volume(0.0);
		let sink = Arc::new(tokio::sync::Mutex::new(sink));
		let scheduler = SpeechScheduler::spawn(Some(sink.clone()), AvatarMotionController::spawn());
		let floor = Arc::new(crate::state::SpeechFloorManager::new());
		let (tx, mut rx) = tokio::sync::broadcast::channel(64);
		let mut tasks = Vec::new();
		let origin = Instant::now();
		let mut events = Vec::new();
		for index in 0..2 {
			let wav = std::fs::read(root.join(format!("agreement-{variant}-{index}.wav"))).unwrap();
			let observer = SpeechLifecycleObserver::new(
				tx.clone(),
				index.to_string(),
				"probe".into(),
				"saved".into(),
				"saved".into(),
				SpeechLane::Assistant,
				1,
			);
			let scheduler = scheduler.clone();
			let floor = floor.clone();
			tasks.push(tokio::spawn(async move {
				scheduler
					.speak_with_floor(
						SpeechLane::Assistant,
						"probe".into(),
						index,
						SpeechQueuePolicy::for_lane(SpeechLane::Assistant),
						Arc::new(SavedWav(wav, None)),
						TtsRequest {
							text: "fixture".into(),
							voice: String::new(),
							speed: 1.0,
							pitch: 0.0,
							volume: 1.0,
							endpoint: String::new(),
							save_path: String::new(),
							extra: Default::default(),
						},
						None,
						Some(observer),
						Some((floor, "human".into())),
					)
					.await
			}));
			if index == 0 {
				loop {
					let event = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
					let first = matches!(
						&event,
						ControlEvent::TtsLifecycle {
							phase: TtsLifecyclePhase::PlaybackStarted,
							..
						}
					);
					events.push((origin.elapsed().as_secs_f64(), event));
					if first {
						break;
					}
				}
			}
		}
		// Both variants use the same offset from the first playback notification.
		let first_start = events.last().unwrap().0;
		tokio::time::sleep_until(tokio::time::Instant::from_std(origin + Duration::from_secs_f64(first_start + 0.5))).await;
		floor.set_held("human", true);
		let human_start = origin.elapsed().as_secs_f64();
		tokio::time::sleep_until(tokio::time::Instant::from_std(origin + Duration::from_secs_f64(first_start + release_offset))).await;
		while let Ok(event) = rx.try_recv() {
			events.push((origin.elapsed().as_secs_f64(), event));
		}
		assert!(
			!events.iter().any(
				|(_, event)| matches!(event, ControlEvent::TtsLifecycle { node_id, phase: TtsLifecyclePhase::PlaybackStarted, .. } if node_id == "1")
			),
			"tail started while human held the floor"
		);
		if release_offset > 5.0 {
			assert!(sink.lock().await.player.empty(), "first segment must finish while the floor remains held");
		}
		let release = origin.elapsed().as_secs_f64();
		floor.set_held("human", false);
		for task in tasks {
			assert!(
				tokio::time::timeout(Duration::from_secs(10), task)
					.await
					.unwrap()
					.unwrap()
					.unwrap()
					.played
			);
		}
		// speak returns after submission; lifecycle Completed is emitted after the player drains.
		loop {
			let event = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
			let done = matches!(&event, ControlEvent::TtsLifecycle { node_id, phase: TtsLifecyclePhase::Completed, .. } if node_id == "1");
			events.push((origin.elapsed().as_secs_f64(), event));
			if done {
				break;
			}
		}
		reports.push(
			serde_json::json!({"variant": variant, "human_start_seconds": human_start, "release_seconds": release, "release_offset_seconds": release_offset, "events": events}),
		);
	}
	std::fs::write(
		root.join(format!("scheduler-yield-probe-{}ms.json", (release_offset * 1000.0).round() as u64)),
		serde_json::to_vec_pretty(&reports).unwrap(),
	)
	.unwrap();
}

/// Exercise the production scheduler, muted audio device and UNMF/Z publisher.
/// Start the renderer on the isolated key, then create "go" in a fresh fixture directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires VAC_LIP_PROBE_DIR with short/medium/long.wav, an audio device and a local UNA receiver"]
async fn muted_lip_sync_over_zenoh() {
	use crate::unmfz_transport::{UnmfzListenConf, UnmfzTransportConf, UnmfzTransportRuntime};
	use std::io::Write;
	use un_motion_frame_zenoh::{Subscriber, TopicMode, ZenohTopicStrategy};

	let dir = std::path::PathBuf::from(std::env::var_os("VAC_LIP_PROBE_DIR").expect("fixture directory"));
	let mut log = std::io::BufWriter::new(std::fs::File::create_new(dir.join("trace.csv")).unwrap());
	let time = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
	let transport = UnmfzTransportRuntime::new(UnmfzTransportConf {
		listen: UnmfzListenConf { enabled: true, ip: std::net::Ipv4Addr::LOCALHOST.into(), port: 46405 },
		..Default::default()
	});
	let config = AvatarMotionConfig {
		base_key_expr: "vac-probe/lip-sync".into(),
		expression: std::env::var("VAC_LIP_PROBE_EXPRESSION").unwrap_or_else(|_| "JawOpen".into()),
		target_link_id: "lip-probe".into(),
		gain: 1.0,
	};
	// Optional per-rig expression fixture, with the same intent mapper and blink masks as live speech.
	let face_path = dir.join("smile.json");
	let mut policies = std::collections::HashMap::new();
	let smile = face_path.exists().then(|| {
		use vac_motion::avatar_intent::{avatar_intent_to_unmf_with_bindings, AvatarIntentMapperOptions};
		let fixture: serde_json::Value = serde_json::from_slice(&std::fs::read(face_path).unwrap()).unwrap();
		policies.insert(config.target_link_id.clone(), serde_json::from_value(fixture["blink"].clone()).unwrap());
		let bindings = serde_json::from_value(fixture["bindings"].clone()).unwrap();
		let intent = serde_json::from_value(serde_json::json!({"intents":[
			{"kind":"expression","name":"smile","intensity":0.45,"duration_ms":1200,"curve":"hold"}
		]})).unwrap();
		let active = avatar_intent_to_unmf_with_bindings(&intent, &AvatarIntentMapperOptions::default(), &bindings).unwrap();
		let neutral = vac_motion::avatar_intent::avatar_intent_neutral_unmf_with_bindings(&intent, 1, &bindings).unwrap();
		(active, neutral)
	});
	let motion = AvatarMotionController::spawn_with_blink_policy(transport.clone(), policies);
	let mut backend = transport.subscriber_backend().unwrap();
	let strategy = ZenohTopicStrategy::new(&config.base_key_expr, TopicMode::Frame).with_schema_major(2);
	let sub = Subscriber::declare(&mut backend, strategy).unwrap();
	motion.prepare(config.clone()).unwrap();
	let sink = crate::AudioSink::open_default().unwrap();
	sink.player.set_volume(0.);
	let sink = Arc::new(tokio::sync::Mutex::new(sink));
	let scheduler = SpeechScheduler::spawn(Some(sink.clone()), motion.clone());
	std::fs::write(dir.join("ready"), b"").unwrap();
	tokio::time::timeout(Duration::from_secs(150), async {
		while !dir.join("go").exists() {
			tokio::time::sleep(Duration::from_millis(25)).await;
		}
	}).await.unwrap();
	let mut fixtures = vec![("short", "今のプレイ、うまくいったね。"), ("medium", "パパもママも、もう準備できた？"), ("long", "マップを開いてみよう。あっ、もうみんな向こうにいるの？")];
	if dir.join("fourth.wav").is_file() { fixtures.push(("fourth", "fixture")); }
	for (name, text) in fixtures {
		let (driver, voice, endpoint): (Arc<dyn TtsDriver>, _, _) = match std::env::var("VAC_COEIROINK_PROBE_URL") {
			Ok(url) => (
				Arc::new(crate::flowgraph::tts::drivers::coeiroink::CoeiroinkDriver),
				std::env::var("VAC_COEIROINK_PROBE_VOICE").unwrap(),
				url,
			),
			Err(_) => {
				let timing = dir.join(format!("{name}.ph"));
				let saved = SavedWav(std::fs::read(dir.join(format!("{name}.wav"))).unwrap(),
					timing.exists().then(|| std::fs::read_to_string(timing).unwrap()));
				let signal = crate::avatar_motion::SpeechSignal::analyze(&saved.0, 1., true).unwrap();
				let scalar = crate::avatar_motion::speech_envelope(&saved.0, 1.).unwrap();
				let track = saved.contacts();
				let mut grid = std::io::BufWriter::new(std::fs::File::create(dir.join(format!("{name}.grid"))).unwrap());
				for k in 0..scalar.len() {
					let pos = Duration::from_nanos((k as u64 * 1_000_000_000).div_ceil(30));
					let m = signal.at(track.as_ref(), pos, config.expression == "viseme:auto");
					write!(grid, "{} {}", scalar[k], crate::avatar_motion::speech_opening(&scalar,track.as_ref(),pos)).unwrap();
					for v in m.vowels.into_iter().chain([m.closure]) { write!(grid, " {v}").unwrap(); }
					writeln!(grid).unwrap();
				}
				(Arc::new(saved), String::new(), String::new())
			},
		};
		let mut token = None;
		let mut released = false;
		if let Some((frame, _)) = &smile {
			let id = motion.begin_semantic(config.base_key_expr.clone(), config.target_link_id.clone()).await.unwrap();
			motion.set_semantic_frame(config.target_link_id.clone(), id, frame.clone()).unwrap();
			token = Some(id);
			writeln!(log, "{},smile,1", time()).unwrap();
			tokio::time::sleep(Duration::from_millis(500)).await;
		}
		while sub.try_recv_frame().unwrap().is_some() {}
		writeln!(log, "{},start,{name}", time()).unwrap();
		let event = scheduler.speak(
			SpeechLane::Assistant, name.into(), 0, SpeechQueuePolicy::for_lane(SpeechLane::Assistant),
			driver,
			TtsRequest {
				text: text.into(), voice, speed: 1., pitch: 0., volume: 1.,
				endpoint, save_path: String::new(), extra: Default::default(),
			},
			Some(config.clone()), None,
		).await.unwrap();
		assert!(event.played);
		let start = Instant::now();
		let mut end = None;
		let mut active = false;
		loop {
			let player = sink.lock().await;
			writeln!(log, "{},audio,{}", time(), player.player.get_pos().as_secs_f64()).unwrap();
			if player.player.empty() && end.is_none() {
				end = Some(Instant::now());
				writeln!(log, "{},drained,1", time()).unwrap();
			}
			drop(player);
			while let Some(frame) = sub.try_recv_frame().unwrap() {
				let face = frame.face.unwrap();
				let value = |key: &str| face.expressions.iter().find(|v| v.name == key).unwrap().value;
				let jaw = if let Some(names) = crate::avatar_motion::speech_shapes(&config.expression) {
					assert!(face.expressions.iter().all(|v| v.name != "JawOpen"));
					let weights = if config.expression.trim() == "viseme:auto" {
						let m = frame.mouth.as_ref().expect("typed speech channel");
						assert_eq!(m.origin, un_motion_frame::MouthOrigin::Speech);
						assert!(face.expressions.iter().all(|e| !names.contains(&e.name.as_str())));
						let [a, i, u, e, o] = m.vowels;
						[a, i, u, e, o, m.closed]
					} else {
						names.map(value)
					};
					let sum: f32 = weights[..5].iter().sum();
					assert!(sum <= 1.0001 && (weights[5] < 1. || sum == 0.));
					writeln!(log, "{},closure,{}", time(), weights[5]).unwrap();
					sum
				} else { value(&config.expression) };
				if smile.is_some() {
					writeln!(log, "{},blink,{}", time(), value("EyeBlinkLeft")).unwrap();
				}
				active |= jaw > 0.1;
				writeln!(log, "{},jaw,{}", time(), jaw).unwrap();
			}
			// As in the avatar play node, publish an explicit neutral before
			// dropping ownership. Absent channels may retain their last value.
			if !released && end.is_some_and(|t| t.elapsed() >= Duration::from_millis(800)) {
				if let (Some(id), Some((_, neutral))) = (token, &smile) {
					motion.set_semantic_frame(config.target_link_id.clone(), id, neutral.clone()).unwrap();
					released = true;
					writeln!(log, "{},smile,0", time()).unwrap();
				}
			}
			if end.is_some_and(|t| t.elapsed() >= Duration::from_millis(1000)) {
				if let Some(id) = token.take() {
					motion.end_semantic(config.target_link_id.clone(), id).unwrap();
				}
			}
			let tail = if smile.is_some() { 1450 } else { 450 };
			if end.is_some_and(|t| t.elapsed() >= Duration::from_millis(tail)) { break; }
			assert!(start.elapsed() < Duration::from_secs(120));
			tokio::time::sleep(Duration::from_millis(3)).await;
		}
		log.flush().unwrap();
		assert!(active);
	}
}
