//! チャネルポイントの報酬を見て、作り、値段や一時停止を変える。

use actix_web::{get, patch, post, web, HttpResponse};
use serde_json::json;

use crate::twitch::channel::{Channel, RewardChange};
use crate::SharedState;

fn answer(result: Result<serde_json::Value, String>) -> HttpResponse {
	match result {
		Ok(value) => HttpResponse::Ok().json(value),
		Err(reason) => HttpResponse::UnprocessableEntity().json(json!({"error": "rewards_failed", "reason": reason})),
	}
}

#[get("/rewards")]
async fn list(state: web::Data<SharedState>) -> HttpResponse {
	answer(
		async {
			let channel = Channel::connect(&state).await?;
			Ok(json!({"available": channel.has_points, "can_manage": channel.can_manage_rewards, "rewards": channel.rewards().await?}))
		}
		.await,
	)
}

#[post("/rewards")]
async fn create(state: web::Data<SharedState>, body: web::Json<RewardChange>) -> HttpResponse {
	answer(async { Channel::connect(&state).await?.create_reward(&body).await.map(|()| json!({"ok": true})) }.await)
}

#[patch("/rewards/{id}")]
async fn change(state: web::Data<SharedState>, id: web::Path<String>, body: web::Json<RewardChange>) -> HttpResponse {
	answer(async { Channel::connect(&state).await?.change_reward(&id, &body).await.map(|()| json!({"ok": true})) }.await)
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(list).service(create).service(change);
}
