//! 配信と録画の始まり・終わりを、OBS と Twitch から知る。頼むのは読むことだけ。
//! 記録を残さない設定でも、最初の画面と片付けのために見ている。

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::time::{interval, Instant, MissedTickBehavior};

use super::{now, Recorder, Source};
use crate::preparation::ObsLink;
use crate::shutdown::ShutdownBroker;
use crate::stream_state::{TwitchObservationSource, DEFAULT_FRESHNESS_SECS};
use crate::twitch::channel::Channel;
use crate::SharedState;

const TICK: Duration = Duration::from_secs(2);
const OBS_RETRY: Duration = Duration::from_secs(15);
const TWITCH_EVERY: Duration = Duration::from_secs(60);
/// OBS が配信を始めてから、Twitch に出るまで。
const TWITCH_SOON: Duration = Duration::from_secs(15);
/// ログインしていない、つながらない時。
const TWITCH_LATER: Duration = Duration::from_secs(120);

pub(crate) async fn spawn(state: &SharedState, shutdown: Arc<ShutdownBroker>) {
	let (recorder, mut events) = {
		let s = state.read().await;
		(s.recap.clone(), s.control_event_tx.subscribe())
	};
	let (counting, stop) = (recorder.clone(), shutdown.clone());
	tokio::spawn(async move {
		let mut tick = interval(TICK);
		loop {
			tokio::select! {
				event = events.recv() => match event {
					Ok(event) => counting.observe(&event),
					Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => log::warn!("《振り返り》 {n} 件を数え損ねました。"),
					Err(_) => return,
				},
				_ = tick.tick() => counting.tick(),
				_ = stop.wait() => return,
			}
		}
	});
	let (watching, stop) = (recorder.clone(), shutdown.clone());
	tokio::spawn(async move {
		tokio::select! { _ = follow_obs(&watching) => {}, _ = stop.wait() => {} }
	});
	let state = Arc::downgrade(state);
	tokio::spawn(async move {
		tokio::select! { _ = follow_twitch(&recorder, state) => {}, _ = shutdown.wait() => {} }
	});
}

async fn follow_obs(recorder: &Recorder) {
	loop {
		if let Ok(link) = ObsLink::find() {
			// 一度切れても、つなぎ直せた時に続きとして読む。つなげない時だけ、止まったとみなす。
			if !link.follow(|message| obs_said(recorder, message)).await {
				recorder.signal(Source::Obs, None, "");
				recorder.signal(Source::Record, None, "");
			}
		}
		tokio::time::sleep(OBS_RETRY).await;
	}
}

fn obs_said(recorder: &Recorder, d: &Value) {
	let reply = &d["responseData"];
	let running = || {
		let passed = reply["outputDuration"].as_i64().unwrap_or(0);
		(reply["outputActive"] == true).then(|| now() - passed)
	};
	if d["requestStatus"]["result"] == true {
		recorder.reach();
		match d["requestType"].as_str() {
			Some("GetStreamStatus") => recorder.signal(Source::Obs, running(), ""),
			Some("GetRecordStatus") => recorder.signal(Source::Record, running(), ""),
			_ => {}
		}
		return;
	}
	let source = match d["eventType"].as_str() {
		Some("StreamStateChanged") => Source::Obs,
		Some("RecordStateChanged") => Source::Record,
		_ => return,
	};
	let data = &d["eventData"];
	match data["outputState"].as_str().and_then(|s| s.strip_prefix("OBS_WEBSOCKET_OUTPUT_")) {
		Some("STARTED") => recorder.signal(source, Some(now()), ""),
		Some("STOPPED") => {
			// フォルダーの名前は残さない。
			let file = data["outputPath"].as_str().unwrap_or_default().rsplit(['/', '\\']).next().unwrap_or_default();
			recorder.signal(source, None, file);
		}
		Some("PAUSED") => recorder.pause(true),
		Some("RESUMED") => recorder.pause(false),
		_ => {}
	}
}

/// Twitch の返事は、配信を止めてもしばらく「配信中」のままになる。
/// 止めたとわかっている配信を、もう一度始まったと読み違えないようにする。
#[derive(Default)]
struct Live {
	start: Option<i64>,
	ended: Option<i64>,
}

impl Live {
	fn end(&mut self) {
		self.ended = self.start.take().or(self.ended);
	}

	fn hear(&mut self, start: Option<i64>) {
		self.start = start.filter(|at| Some(*at) != self.ended);
	}
}

async fn follow_twitch(recorder: &Recorder, state: std::sync::Weak<tokio::sync::RwLock<crate::State>>) {
	let mut tick = interval(TICK);
	tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
	let (mut live, mut channel, mut next) = (Live::default(), None::<Channel>, Instant::now());
	let (mut told, mut obs) = (String::new(), false);
	loop {
		tick.tick().await;
		let Some(state) = state.upgrade() else { return };
		let registry = state.read().await.twitch_stream_state.clone();
		if let Some(online) = registry.snapshot(DEFAULT_FRESHNESS_SECS).await.online.filter(|online| online.observed_at != told) {
			told = online.observed_at;
			if online.source == TwitchObservationSource::EventsubStreamOffline {
				live.end();
				recorder.signal(Source::Twitch, None, "");
			} else if online.value != live.start.is_some() {
				next = Instant::now();
			}
		}
		let obs_now = recorder.is_on(Source::Obs);
		if obs_now != obs {
			obs = obs_now;
			if obs {
				live.ended = None;
				next = Instant::now();
			} else {
				live.end();
				recorder.signal(Source::Twitch, None, "");
			}
		}
		if Instant::now() < next {
			continue;
		}
		if channel.is_none() {
			channel = Channel::connect(&state).await.ok();
		}
		let Some(open) = &channel else {
			next = Instant::now() + TWITCH_LATER;
			continue;
		};
		match open.live().await {
			Ok(found) => {
				recorder.reach();
				live.hear(found.as_ref().map(|f| f.start));
				recorder.signal(Source::Twitch, live.start, "");
				if let Some(found) = found.filter(|_| live.start.is_some()) {
					recorder.info(&found.title, &found.category);
				}
				next = Instant::now() + if obs && live.start.is_none() { TWITCH_SOON } else { TWITCH_EVERY };
			}
			Err(_) => {
				// 鍵が古くなったのかもしれないので、次は読み直す。
				channel = None;
				next = Instant::now() + TWITCH_LATER;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn obs_replies_and_events_become_starts_and_stops() {
		let dir = std::env::temp_dir().join(format!("unc-recap-obs-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let r = Recorder::new(Some(&dir.join("conf.toml")));
		let reply = |what: &str, active: bool| json!({"requestType": what, "requestStatus": {"result": true}, "responseData": {"outputActive": active, "outputDuration": 90_000}});
		obs_said(&r, &reply("GetStreamStatus", false));
		assert_eq!(r.current(), None);
		obs_said(&r, &reply("GetRecordStatus", true));
		let id = r.current().unwrap();
		let event = |what: &str, state: &str| json!({"eventType": what, "eventData": {"outputState": format!("OBS_WEBSOCKET_OUTPUT_{state}"), "outputPath": r"D:\private name\cut.mkv"}});
		for (what, state) in [("RecordStateChanged", "PAUSED"), ("RecordStateChanged", "RESUMED"), ("StreamStateChanged", "STARTING"), ("RecordStateChanged", "STOPPED")] {
			obs_said(&r, &event(what, state));
		}
		assert_eq!(r.current(), None);
		let text = std::fs::read_to_string(dir.join("recaps").join(format!("{id}.jsonl"))).unwrap();
		assert!(text.contains("cut.mkv") && !text.contains("private"));
		let s = super::super::summarize(&id, &r.lines(&id).unwrap(), None);
		assert!((89_000..=95_000).contains(&(s.end - s.start)), "{s:?}");
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn a_finished_stream_that_twitch_still_shows_does_not_start_again() {
		let mut live = Live::default();
		live.hear(Some(5));
		live.end();
		live.end();
		live.hear(Some(5));
		assert_eq!(live.start, None);
		live.hear(Some(9));
		assert_eq!(live.start, Some(9));
	}
}
