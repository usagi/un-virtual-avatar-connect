//! CoeiroInk TTS ドライバ。
//!
//! リップシンク時のみ音素区間を取得し、通常の合成と旧エンジンには /v1/synthesis を使う。
//! エンドポイント既定は `http://127.0.0.1:50032`。
//!
//! ## `voice` の構文
//!
//! - `"uuid:style_id"` 形式のみ受理（CoeiroInk の仕様上、speaker_uuid は必須、style_id も数値で固定）。
//! - 空 or 形式不正は `Config` エラー。
//!
//! ## 正規化パラメータのマッピング
//!
//! - `req.speed`  → `speedScale` (1.0=標準)
//! - `req.pitch`  → `pitchScale` (0.0=標準)
//! - `req.volume` → `volumeScale`
//! - `extra.intonation_scale` / `extra.pre_phoneme_length` / `extra.post_phoneme_length` / `extra.output_sampling_rate`

use super::super::driver::{
	TtsDriver, TtsError, TtsParamEntry, TtsParamSchema, TtsParamType, TtsRequest, TtsSynthesis, extra_f64, extra_i64,
};
use async_trait::async_trait;
use rodio::Source;
use serde::Serialize;
use serde_json::{Value, json};
use un_motion_lipsync::{LipTrack, SAMPLE_RATE};

pub struct CoeiroinkDriver;

const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:50032";

#[derive(Serialize)]
#[allow(non_snake_case)]
struct SynthesisRequest<'a> {
	speakerUuid: &'a str,
	styleId: i64,
	text: &'a str,
	speedScale: f64,
	volumeScale: f64,
	pitchScale: f64,
	intonationScale: f64,
	prePhonemeLength: f64,
	postPhonemeLength: f64,
	outputSamplingRate: u32,
}

fn parse_voice(voice: &str) -> Result<(&str, i64), TtsError> {
	let v = voice.trim();
	let (uuid, rest) = v
		.split_once(':')
		.ok_or_else(|| TtsError::Config(format!("CoeiroInk の voice は 'uuid:style_id' 形式が必要です（got: '{v}'）")))?;
	let style_id = rest
		.trim()
		.parse::<i64>()
		.map_err(|_| TtsError::Config(format!("CoeiroInk の voice 末尾 style_id が整数ではありません: '{v}'")))?;
	Ok((uuid.trim(), style_id))
}

#[async_trait]
impl TtsDriver for CoeiroinkDriver {
	fn name(&self) -> &'static str {
		"coeiroink"
	}
	fn params_schema(&self) -> TtsParamSchema {
		TtsParamSchema {
			entries: vec![
				TtsParamEntry {
					key: "intonation_scale",
					ty: TtsParamType::Float,
					description: "intonationScale (default 1.0)",
				},
				TtsParamEntry {
					key: "pre_phoneme_length",
					ty: TtsParamType::Float,
					description: "prePhonemeLength (default 0.1)",
				},
				TtsParamEntry {
					key: "post_phoneme_length",
					ty: TtsParamType::Float,
					description: "postPhonemeLength (default 0.1)",
				},
				TtsParamEntry {
					key: "output_sampling_rate",
					ty: TtsParamType::Int,
					description: "outputSamplingRate (default 48000)",
				},
			],
		}
	}

	async fn synthesize(&self, req: &TtsRequest) -> Result<TtsSynthesis, TtsError> {
		Ok(synthesize(req, false).await?.0)
	}

	async fn synthesize_with_lips(&self, req: &TtsRequest) -> Result<(TtsSynthesis, Option<LipTrack>), TtsError> {
		synthesize(req, true).await
	}
}

async fn synthesize(req: &TtsRequest, timed: bool) -> Result<(TtsSynthesis, Option<LipTrack>), TtsError> {
	let base = if req.endpoint.is_empty() {
		DEFAULT_ENDPOINT
	} else {
		req.endpoint.as_str()
	};
	let url = format!("{}/v1/synthesis", base.trim_end_matches('/'));

	let (uuid, style_id) = parse_voice(&req.voice)?;

	let body = SynthesisRequest {
		speakerUuid: uuid,
		styleId: style_id,
		text: &req.text,
		speedScale: req.speed,
		volumeScale: req.volume,
		pitchScale: req.pitch,
		intonationScale: extra_f64(&req.extra, "intonation_scale").unwrap_or(1.0),
		prePhonemeLength: extra_f64(&req.extra, "pre_phoneme_length").unwrap_or(0.1),
		postPhonemeLength: extra_f64(&req.extra, "post_phoneme_length").unwrap_or(0.1),
		outputSamplingRate: extra_i64(&req.extra, "output_sampling_rate").unwrap_or(48000).max(8000) as u32,
	};

	let client = reqwest::Client::builder()
		.timeout(std::time::Duration::from_secs(300))
		.build()
		.map_err(|e| TtsError::Network(e.to_string()))?;
	if timed {
		match timed_speech(&client, base.trim_end_matches('/'), &body).await {
			Ok((wav, track)) => return Ok((TtsSynthesis::Wav(wav), track)),
			Err(err) if err.status().is_some_and(|s| matches!(s.as_u16(), 404 | 405 | 422 | 501)) || err.is_decode() => {
				log::warn!("COEIROINK timing API unavailable ({err}), using synthesis");
			}
			Err(err) if err.is_status() => return Err(TtsError::Synthesis(err.to_string())),
			Err(err) => return Err(TtsError::Network(err.to_string())),
		}
	}
	let resp = client
		.post(&url)
		.json(&body)
		.send()
		.await
		.map_err(|e| TtsError::Network(format!("POST {url}: {e}")))?;
	let status = resp.status();
	if !status.is_success() {
		let t = resp.text().await.unwrap_or_default();
		return Err(TtsError::Synthesis(format!("CoeiroInk HTTP {status}: {t}")));
	}
	let wav = resp.bytes().await.map_err(|e| TtsError::Network(format!("body: {e}")))?.to_vec();

	Ok((TtsSynthesis::Wav(wav), None))
}

async fn timed_speech(
	client: &reqwest::Client,
	base: &str,
	body: &SynthesisRequest<'_>,
) -> reqwest::Result<(Vec<u8>, Option<LipTrack>)> {
	let mut prediction: Value = client
		.post(format!("{base}/v1/predict_with_duration"))
		.json(&json!({
			"speakerUuid": body.speakerUuid, "styleId": body.styleId, "text": body.text, "speedScale": body.speedScale
		}))
		.send()
		.await?
		.error_for_status()?
		.json()
		.await?;
	// Trim settings must match /process, not the raw prediction's buffers.
	let mut args = json!({"startTrimBuffer": 0.0, "endTrimBuffer": 0.1});
	for key in ["wavBase64", "moraDurations"] {
		args[key] = prediction.get_mut(key).map(Value::take).unwrap_or_default();
	}
	let timing = client
		.post(format!("{base}/v1/estimate_f0"))
		.timeout(std::time::Duration::from_secs(5))
		.json(&args);
	args["volumeScale"] = json!(body.volumeScale);
	args["pitchScale"] = json!(body.pitchScale);
	args["intonationScale"] = json!(body.intonationScale);
	args["prePhonemeLength"] = json!(body.prePhonemeLength);
	args["postPhonemeLength"] = json!(body.postPhonemeLength);
	args["outputSamplingRate"] = json!(body.outputSamplingRate);
	let wav = client
		.post(format!("{base}/v1/process"))
		.json(&args)
		.send()
		.await?
		.error_for_status()?
		.bytes()
		.await?
		.to_vec();
	let estimated = async { timing.send().await?.error_for_status()?.json::<Value>().await }.await;
	let track = match estimated {
		Ok(data) => {
			let duration = rodio::Decoder::new(std::io::Cursor::new(wav.clone()))
				.ok()
				.and_then(|d| d.total_duration());
			let track = duration.and_then(|d| contacts(&data, body.prePhonemeLength, body.postPhonemeLength, d.as_secs_f64()));
			if track.is_none() {
				log::warn!("COEIROINK invalid timing, using WAV envelope");
			}
			track
		}
		Err(err) => {
			log::warn!("COEIROINK estimate_f0: {err}, using WAV envelope");
			None
		}
	};
	Ok((wav, track))
}

// estimate_f0 uses 1 ms bins, unlike predict_with_duration's raw sample offsets.
fn contacts(data: &Value, pre: f64, post: f64, duration: f64) -> Option<LipTrack> {
	let bins = data["f0"].as_array()?.len() as u64;
	if bins == 0
		|| ![pre, post, duration].iter().all(|s| s.is_finite() && *s >= 0.)
		|| ((duration - pre - post) * 1000. - bins as f64).abs() > 1.0
	{
		return None;
	}
	let samples = (duration * SAMPLE_RATE as f64).round() as u64;
	let start = (pre * SAMPLE_RATE as f64).round() as u64;
	let mut seq = Vec::new();
	if start > 0 {
		seq.push(("pau", start));
	}
	let mut cursor = 0;
	for mora in data["moraDurations"].as_array()? {
		for p in mora["phonemePitches"].as_array()? {
			let range = &p["wavRange"];
			let end = range["end"].as_u64()?;
			if range["start"].as_u64()? != cursor || end < cursor || end > bins {
				return None;
			}
			if end == cursor {
				continue;
			}
			seq.push((p["phoneme"].as_str()?, (start + end * SAMPLE_RATE as u64 / 1000).min(samples)));
			cursor = end;
		}
	}
	if cursor != bins {
		return None;
	}
	if seq.last()?.1 < samples {
		seq.push(("pau", samples));
	}
	LipTrack::from_japanese(seq, samples)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::flowgraph::tts::driver::AudioContext;

	#[test]
	fn parse_voice_ok() {
		let (u, s) = parse_voice("abc-def:3").unwrap();
		assert_eq!(u, "abc-def");
		assert_eq!(s, 3);
	}

	#[test]
	fn parse_voice_missing_colon_errors() {
		assert!(matches!(parse_voice("no_colon"), Err(TtsError::Config(_))));
	}

	#[test]
	fn parse_voice_non_integer_style() {
		assert!(matches!(parse_voice("uuid:abc"), Err(TtsError::Config(_))));
	}

	#[tokio::test]
	async fn unreachable_endpoint_yields_network_error() {
		let d = CoeiroinkDriver;
		let req = TtsRequest {
			text: "test".into(),
			voice: "abc:0".into(),
			speed: 1.0,
			pitch: 0.0,
			volume: 1.0,
			endpoint: "http://127.0.0.1:1".into(),
			save_path: String::new(),
			extra: std::collections::BTreeMap::new(),
		};
		let audio = AudioContext { sink: None };
		let err = d.speak(req, &audio).await.unwrap_err();
		assert!(matches!(err, TtsError::Network(_)));
	}
	#[test]
	fn trimmed_contacts_follow_the_processed_clock() {
		let mut data = json!({"f0":vec![0;100],"moraDurations":[{"phonemePitches":[
			{"phoneme":"p","wavRange":{"start":0,"end":0}},
			{"phoneme":"a","wavRange":{"start":0,"end":30}},
			{"phoneme":"m","wavRange":{"start":30,"end":60}},
			{"phoneme":"o","wavRange":{"start":60,"end":100}}
		]}]});
		let track = contacts(&data, 0.1, 0.05, 0.2495).unwrap();
		let at = |ms| crate::avatar_motion::speech_opening(&[1.; 10], Some(&track), std::time::Duration::from_millis(ms));
		assert_eq!(at(100), 1.);
		assert_eq!(at(120), 0.5);
		assert_eq!(at(130), 0.);
		assert_eq!(at(159), 0.);
		assert_eq!(at(180), 1.);
		assert_eq!(at(250), 0.);
		assert!(contacts(&data, 0.1, 0.05, 0.35).is_none());
		assert!(contacts(&data, 0., 0., 0.1).is_some());
		for start in [29, 31, 65] {
			data["moraDurations"][0]["phonemePitches"][2]["wavRange"]["start"] = json!(start);
			assert!(contacts(&data, 0., 0., 0.1).is_none());
		}
	}

	#[tokio::test]
	#[ignore = "needs isolated COEIROINK, VAC_COEIROINK_PROBE_VOICE, and a real output device (muted)"]
	async fn coeiroink_device_probe() {
		use crate::flowgraph::{socket::SocketValue, tts::driver::PlaybackPosition};
		use std::time::{Duration, Instant};
		let voice = std::env::var("VAC_COEIROINK_PROBE_VOICE").unwrap();
		let endpoint = std::env::var("VAC_COEIROINK_PROBE_URL").unwrap();
		let device = crate::AudioSink::open_default().unwrap();
		device.player.set_volume(0.);
		let sink = std::sync::Arc::new(tokio::sync::Mutex::new(device));
		let audio = AudioContext { sink: Some(&sink) };
		for (i, (text, speed, pitch, pre, post, rate)) in [
			("今のプレイ、うまくいったね。", 1., 0., 0.1, 0.1, 48000),
			("今のプレイ、うまくいったね。", 1.2, 0., 0.1, 0.1, 48000),
			(
				"マップを開いてみよう。あっ、もうみんな向こうにいるの？",
				0.85,
				0.,
				0.24,
				0.16,
				24000,
			),
			("パパもママも、もう準備できた？", 1., 0.05, 0.1, 0.1, 48000),
		]
		.into_iter()
		.enumerate()
		{
			let req = TtsRequest {
				text: text.into(),
				voice: voice.clone(),
				speed,
				pitch,
				volume: 1.,
				endpoint: endpoint.clone(),
				save_path: String::new(),
				extra: [
					("pre_phoneme_length".into(), SocketValue::Float(pre)),
					("post_phoneme_length".into(), SocketValue::Float(post)),
					("output_sampling_rate".into(), SocketValue::Int(rate)),
				]
				.into_iter()
				.collect(),
			};
			let (TtsSynthesis::Wav(wav), Some(track)) = CoeiroinkDriver.synthesize_with_lips(&req).await.unwrap() else {
				panic!("missing timing for {i}")
			};
			let levels = crate::avatar_motion::speech_envelope(&wav, 1.).unwrap();
			// Sweep the actual track independently of the phase of the 30 Hz clock.
			for ms in 0..(levels.len() as u64 * 1000 / 30) {
				let pos = Duration::from_millis(ms);
				let old = crate::avatar_motion::speech_opening(&levels, None, pos);
				let new = crate::avatar_motion::speech_opening(&levels, Some(&track), pos);
				println!("GRID51,{i},{ms},{old},{new}");
			}
			let (clock, tracker) = PlaybackPosition::pair();
			assert_eq!(clock.elapsed(), None);
			assert!(audio.play_wav_if(wav, Some(tracker), || true).await.unwrap());
			let origin = Instant::now();
			let mut seen = false;
			let mut last = Duration::ZERO;
			let mut ticks = tokio::time::interval(Duration::from_nanos(1_000_000_000 / 30));
			ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
			loop {
				ticks.tick().await;
				assert!(origin.elapsed() < Duration::from_secs(15));
				if let Some(pos) = clock.elapsed() {
					assert!(pos >= last);
					last = pos;
					seen = true;
					let old = crate::avatar_motion::speech_opening(&levels, None, pos);
					let new = crate::avatar_motion::speech_opening(&levels, Some(&track), pos);
					assert!(new >= 0. && new <= old);
					println!("L51,{i},{},{},{old},{new}", origin.elapsed().as_micros(), pos.as_micros());
				} else if seen {
					break;
				}
			}
			println!("END51,{i},{}", origin.elapsed().as_micros());
		}
	}
}
