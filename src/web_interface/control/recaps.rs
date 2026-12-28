//! 配信の振り返りを見る・印を付ける・消す。

use actix_web::{delete, get, post, put, web, HttpResponse};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::recap::{now, summarize, Recorder, Summary};
use crate::twitch::channel::Channel;
use crate::SharedState;

/// 配信を終えてから、クリップが作られるまで待つ長さ。
const CLIPS_AFTER: i64 = 24 * 60 * 60_000;

fn answer(result: Result<Value, String>) -> HttpResponse {
	match result {
		Ok(value) => HttpResponse::Ok().json(value),
		Err(reason) => HttpResponse::UnprocessableEntity().json(json!({"error": "recap_failed", "reason": reason})),
	}
}

fn summary(recorder: &Recorder, id: &str) -> Result<Summary, String> {
	let live = recorder.current().as_deref() == Some(id);
	Ok(summarize(id, &recorder.lines(id)?, live.then(now)))
}

/// 一覧に要る分だけ。
fn listed(recorder: &Recorder) -> Value {
	let items: Vec<Value> = recorder
		.ids()
		.iter()
		.filter_map(|id| summary(recorder, id).ok())
		.map(|s| json!({"id": s.id, "start": s.start, "end": s.end, "title": s.title, "category": s.category, "streamed": s.streamed}))
		.collect();
	json!({"on": recorder.enabled(), "current": recorder.current(), "items": items})
}

async fn recorder(state: &SharedState) -> std::sync::Arc<Recorder> {
	state.read().await.recap.clone()
}

/// ファイルを読む仕事を、ほかの返事を待たせない所でする。
async fn away(state: &SharedState, work: impl FnOnce(&Recorder) -> Result<Value, String> + Send + 'static) -> HttpResponse {
	let recorder = recorder(state).await;
	answer(web::block(move || work(&recorder)).await.unwrap_or_else(|e| Err(e.to_string())))
}

#[get("/recaps")]
async fn list(state: web::Data<SharedState>) -> HttpResponse {
	away(&state, |r| Ok(listed(r))).await
}

#[get("/recaps/now")]
async fn current(state: web::Data<SharedState>) -> HttpResponse {
	away(&state, |r| Ok(json!({"current": r.current(), "live": r.busy(), "known": r.can_tell()}))).await
}

#[get("/recaps/{id}")]
async fn one(state: web::Data<SharedState>, id: web::Path<String>) -> HttpResponse {
	away(&state, move |r| summary(r, &id).map(|s| json!(s))).await
}

#[delete("/recaps/{id}")]
async fn remove(state: web::Data<SharedState>, id: web::Path<String>) -> HttpResponse {
	away(&state, move |r| r.remove(&id).map(|()| listed(r))).await
}

#[derive(Deserialize)]
struct Switch {
	on: bool,
}

#[put("/recaps")]
async fn switch(state: web::Data<SharedState>, body: web::Json<Switch>) -> HttpResponse {
	away(&state, move |r| r.enable(body.on).map(|()| listed(r))).await
}

#[post("/recaps/mark")]
async fn mark(state: web::Data<SharedState>) -> HttpResponse {
	away(&state, |r| r.mark().map(|()| json!({"ok": true}))).await
}

/// Twitch に残っている動画とクリップ。
#[get("/recaps/{id}/twitch")]
async fn twitch(state: web::Data<SharedState>, id: web::Path<String>) -> HttpResponse {
	let found = async {
		let recap = summary(&*recorder(&state).await, &id)?;
		let channel = Channel::connect(&state).await?;
		let (video, mut clips) = tokio::try_join!(channel.video(recap.start), channel.clips(recap.start, (recap.end + CLIPS_AFTER).min(now())))?;
		// 次の日までに作られた、別の配信のクリップを混ぜない。
		if let Some(video) = &video {
			clips.retain(|clip| clip.video.is_empty() || clip.video == *video);
		}
		Ok(json!({"video": video, "clips": clips}))
	};
	answer(found.await)
}

#[derive(Deserialize)]
struct Page {
	url: String,
}

/// Twitch の動画かクリップを、ふだんのブラウザーで開く。
#[post("/recaps/open")]
async fn open(body: web::Json<Page>) -> HttpResponse {
	let url = body.into_inner().url;
	let host = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next());
	if !matches!(host, Some("www.twitch.tv" | "clips.twitch.tv")) {
		return answer(Err("Twitch のページではありません。".into()));
	}
	let opened = web::block(move || webbrowser::open(&url)).await;
	answer(matches!(opened, Ok(Ok(()))).then(|| json!({"ok": true})).ok_or_else(|| "ブラウザーを開けませんでした。".into()))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(list).service(current).service(mark).service(open).service(switch).service(twitch).service(one).service(remove);
}
