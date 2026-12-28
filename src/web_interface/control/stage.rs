//! 配信に重ねる画面(`/obs`)の見た目を決め、試し、いま出し、止める。

use actix_web::{get, post, put, web, HttpResponse};
use serde::Deserialize;
use serde_json::json;

use crate::state::DataSource;
use crate::web_interface::stage::{feed::Facts, own::Own, Look, Stage, EFFECTS, KINDS, TEST_SOURCE};
use crate::{ChannelDatum, SharedState};

const CHANNEL: &str = "stream-alerts";

fn failed(reason: impl ToString) -> HttpResponse {
	HttpResponse::UnprocessableEntity().json(json!({"error": "stage_failed", "reason": reason.to_string()}))
}

/// 画面だけへ出す。AI、読み上げ、配線には届けない。
async fn put_on(state: &SharedState, flag: &str, content: String, meta: serde_json::Value) -> HttpResponse {
	let mut cd = ChannelDatum::new(CHANNEL.into(), content).with_flag(flag).with_source(DataSource::new(TEST_SOURCE));
	cd.meta = meta.as_object().cloned().unwrap_or_default().into_iter().collect();
	let id = cd.get_id();
	state.read().await.push_channel_datum_output_only(cd).await;
	HttpResponse::Ok().json(json!({"ok": true, "id": id}))
}

#[get("/stage")]
async fn get_stage(stage: web::Data<Stage>) -> HttpResponse {
	let own = stage.clone().into_inner();
	let pages = match web::block(move || own.pages()).await {
		Ok(Ok(pages)) => pages,
		Ok(Err(reason)) => return failed(reason),
		Err(error) => return failed(error),
	};
	HttpResponse::Ok().json(json!({"look": stage.look(), "own": stage.own(), "pages": pages, "folder": stage.folder(), "watched": stage.is_watched(), "default_size": stage.has_default_size()}))
}

/// ファイルを扱う仕事を、ほかの返事を待たせずに行う。
async fn work(act: impl FnOnce() -> Result<serde_json::Value, String> + Send + 'static) -> HttpResponse {
	match web::block(act).await {
		Ok(Ok(value)) => HttpResponse::Ok().json(value),
		Ok(Err(reason)) => failed(reason),
		Err(error) => failed(error),
	}
}

#[put("/stage")]
async fn put_stage(stage: web::Data<Stage>, look: web::Json<Look>) -> HttpResponse {
	work(move || stage.set_look(look.into_inner()).map(|()| json!({"ok": true}))).await
}

/// 自作のページに任せること。ページを出すのは `publish`。
#[derive(Deserialize)]
struct Parts {
	alerts: bool,
	effects: bool,
	subtitles: bool,
	/// 用意した見た目に戻す。
	#[serde(default)]
	leave: bool,
}

#[put("/stage/own")]
async fn put_own(stage: web::Data<Stage>, parts: web::Json<Parts>) -> HttpResponse {
	let Parts { alerts, effects, subtitles, leave } = parts.into_inner();
	work(move || {
		let page = if leave { String::new() } else { stage.own().page };
		stage.set_own(Own { page, alerts, effects, subtitles }).map(|()| json!({"ok": true}))
	})
	.await
}

#[derive(Deserialize)]
struct New {
	/// いまの見た目から写すか。`false` なら、いちばん小さなページ。
	from_look: bool,
}

#[post("/stage/pages")]
async fn create_page(stage: web::Data<Stage>, body: web::Json<New>) -> HttpResponse {
	work(move || {
		let name = stage.create_page(body.from_look)?;
		Ok(json!({"folder": stage.page_folder(&name)?, "name": name}))
	})
	.await
}

#[derive(Deserialize)]
struct Page {
	name: String,
}

#[post("/stage/pages/publish")]
async fn publish_page(stage: web::Data<Stage>, body: web::Json<Page>) -> HttpResponse {
	work(move || stage.publish_page(&body.name).map(|()| json!({"ok": true}))).await
}

#[post("/stage/pages/folder")]
async fn page_folder(stage: web::Data<Stage>, body: web::Json<Page>) -> HttpResponse {
	work(move || Ok(json!({"folder": stage.page_folder(&body.name)?}))).await
}

#[derive(Deserialize)]
struct Try {
	kind: String,
	label: String,
	text: String,
}

#[post("/stage/try")]
async fn try_notice(state: web::Data<SharedState>, body: web::Json<Try>) -> HttpResponse {
	let Try { kind, label, text } = body.into_inner();
	let Some((_, types)) = KINDS.iter().find(|(name, _)| *name == kind) else { return failed("その種類のお知らせはありません。") };
	let japanese = text.chars().any(|c| matches!(c, 'ぁ'..='ん'));
	put_on(&state, "obs.event.notice", text, json!({"event_type": types[0], "quick_effect_label": label, "facts": Facts::sample(&kind, japanese)})).await
}

#[derive(Deserialize)]
struct Effect {
	name: String,
}

#[post("/stage/effect")]
async fn play_effect(state: web::Data<SharedState>, body: web::Json<Effect>) -> HttpResponse {
	if !EFFECTS.contains(&body.name.as_str()) {
		return failed("その演出はありません。");
	}
	put_on(&state, &format!("obs.effect.{}", body.name), body.name.clone(), json!({})).await
}

/// 最後のお知らせを、もう一度出す。
#[post("/stage/again")]
async fn again(state: web::Data<SharedState>) -> HttpResponse {
	let last = {
		let data = state.read().await.channel_data.clone();
		let data = data.read().await;
		data.iter().rev().find(|cd| cd.has_flag("obs.event.notice")).cloned()
	};
	let Some(last) = last else { return failed("まだ、お知らせは届いていません。") };
	let mut meta: serde_json::Map<_, _> = last.meta.into_iter().collect();
	// 「同じ出来事は1度だけ」の印を外す。
	meta.remove("event_id");
	put_on(&state, "obs.event.notice", last.content, meta.into()).await
}

#[post("/stage/stop")]
async fn stop(stage: web::Data<Stage>) -> HttpResponse {
	stage.stop();
	HttpResponse::Ok().json(json!({"ok": true}))
}

#[post("/stage/folder")]
async fn folder(stage: web::Data<Stage>) -> HttpResponse {
	let Some(folder) = stage.folder() else { return failed("設定の保存先を特定できません。") };
	match std::fs::create_dir_all(&folder) {
		Ok(()) => HttpResponse::Ok().json(json!({"folder": folder})),
		Err(error) => failed(error),
	}
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(create_page).service(publish_page).service(page_folder).service(put_own);
	cfg.service(get_stage).service(put_stage).service(try_notice).service(play_effect).service(again).service(stop).service(folder);
}
