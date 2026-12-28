//! Profile-scoped game preparation. No stream-start or chat operation.
use crate::{SharedState, twitch::oauth};
use actix_web::{HttpRequest, HttpResponse, web};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.route("/game-prep", web::post().to(handle));
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Action {
	Load,
	Hotkey {
		enable: bool,
	},
	Save {
		revision: String,
		catalog: Value,
	},
	Windows,
	Channel {
		title: String,
		category: String,
		broadcaster: String,
	},
	Panel {
		notice: bool,
		monitor: i32,
		corner: String,
	},
}
fn load(path: &Path) -> Result<Value, &'static str> {
	let data = match std::fs::read(path) {
		Ok(bytes) => bytes,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
		_ => return Err("配信履歴を読み込めません"),
	};
	let catalog = if !path.exists() && data.is_empty() {
		Value::Null
	} else {
		serde_json::from_slice(&data).map_err(|_| "配信履歴が破損しています")?
	};
	Ok(json!({"catalog":catalog,"revision":blake3::hash(&data).to_hex().to_string()}))
}
fn store(path: &Path, revision: &str, catalog: Value) -> Result<Value, &'static str> {
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _guard = LOCK.lock().map_err(|_| "履歴保存の競合")?;
	if load(path)?["revision"] != revision {
		return Err("別の画面で更新されました。再読み込みしてください");
	}
	if catalog["version"] != 1 || !catalog["games"].is_array() {
		return Err("ゲーム設定の形式が不正です");
	}
	let data = serde_json::to_vec(&catalog).map_err(|_| "履歴の変換に失敗しました")?;
	crate::profile_store::write_config_transaction(path, &data).map_err(|_| "配信履歴を保存できません")?;
	Ok(json!({"revision":blake3::hash(&data).to_hex().to_string()}))
}

async fn handle(req: HttpRequest, state: web::Data<SharedState>, body: web::Json<Action>) -> HttpResponse {
	if !req.peer_addr().is_some_and(|p| p.ip().is_loopback())
		|| req.headers().get("sec-fetch-site").is_some_and(|v| v != "same-origin")
		|| !req.headers().contains_key("x-vac-game-prep")
	{
		return HttpResponse::Forbidden().finish();
	}
	let action = body.into_inner();
	let result = match action {
		Action::Load | Action::Save { .. } => {
			let Some(source) = state.read().await.conf_source_path.clone() else {
				return HttpResponse::Conflict().json(json!({"reason":"プロファイルを指定してください"}));
			};
			let path = source.with_extension("game-prep.json");
			match action {
				Action::Save { revision, catalog } => store(&path, &revision, catalog),
				_ => load(&path),
			}
		}
		#[cfg(windows)]
		Action::Hotkey { enable } => crate::desktop::hotkey(enable),
		#[cfg(windows)]
		Action::Windows => crate::flowgraph::nodes::window::game_windows()
			.map(Value::Array)
			.map_err(|_| "ウィンドウを取得できません"),
		#[cfg(windows)]
		Action::Panel { notice, monitor, corner } => web::block(move || crate::desktop::game_panel(notice, monitor, &corner))
			.await
			.unwrap_or(Err("表示処理に失敗しました")),
		#[cfg(not(windows))]
		Action::Hotkey { .. } | Action::Windows | Action::Panel { .. } => Err("Windows のデスクトップ版で利用できます"),
		Action::Channel {
			title,
			category,
			broadcaster,
		} => channel(&state, &title, &category, &broadcaster).await,
	};
	match result {
		Ok(v) => HttpResponse::Ok().json(v),
		Err(reason) => HttpResponse::Conflict().json(json!({"reason":reason})),
	}
}

async fn channel(state: &SharedState, title: &str, category: &str, expected: &str) -> Result<Value, &'static str> {
	if !(1..=140).contains(&title.trim().chars().count()) || category.trim().is_empty() {
		return Err("タイトルとカテゴリーを確認してください");
	}
	let twitch = state.read().await.twitch.clone().ok_or("Twitch 未設定")?;
	let es = twitch.eventsub.as_ref().ok_or("配信者の認証設定が必要です")?;
	let login = es
		.broadcaster_login
		.as_deref()
		.map(str::trim)
		.filter(|v| !v.is_empty())
		.unwrap_or(twitch.username.trim())
		.trim_start_matches('#');
	if login.is_empty() || !login.eq_ignore_ascii_case(expected.trim().trim_start_matches('#')) {
		return Err("配信者が一致しません。接続設定を確認してください");
	}
	let id = oauth::resolve_twitch_client_id(es);
	let manual = std::env::var("VAC_TWITCH_USER_ACCESS_TOKEN")
		.ok()
		.filter(|v| !v.trim().is_empty())
		.or_else(|| es.user_access_token.clone());
	let token = match manual {
		Some(t) if !t.trim().is_empty() => t,
		_ => oauth::try_load_valid_token_for(&oauth::OAuthIdent::for_broadcaster(es))
			.await
			.ok_or("配信者として Twitch に接続してください")?,
	};
	let client = reqwest::Client::builder()
		.timeout(Duration::from_secs(8))
		.build()
		.map_err(|_| "Twitch 接続エラー")?;
	let auth = |r: reqwest::RequestBuilder| r.header("Client-Id", &id).bearer_auth(token.trim());
	let get = |url: &'static str| auth(client.get(url));
	let user = get("https://api.twitch.tv/helix/users")
		.send()
		.await
		.and_then(|v| v.error_for_status())
		.map_err(|_| "Twitch 認証を確認してください")?
		.json::<Value>()
		.await
		.map_err(|_| "認証情報を確認できません")?;
	let user = &user["data"][0];
	if !user["login"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(login)) {
		return Err("Twitch の認証アカウントが配信者と異なります");
	}
	let uid = user["id"].as_str().ok_or("配信者 ID なし")?;
	let games = get("https://api.twitch.tv/helix/games")
		.query(&[("name", category.trim())])
		.send()
		.await
		.and_then(|v| v.error_for_status())
		.map_err(|_| "カテゴリー検索失敗")?
		.json::<Value>()
		.await
		.map_err(|_| "カテゴリー確認失敗")?;
	let game = games["data"][0]["id"]
		.as_str()
		.ok_or("Twitch の正確なカテゴリー名を指定してください")?;
	const URL: &str = "https://api.twitch.tv/helix/channels";
	let query = [("broadcaster_id", uid)];
	auth(client.patch(URL))
		.query(&query)
		.json(&json!({"title":title,"game_id":game}))
		.send()
		.await
		.and_then(|r| r.error_for_status())
		.map_err(|_| "Twitch 更新失敗。配信者の channel:manage:broadcast 権限と接続を確認してください")?;
	for delay in [0, 450, 1100] {
		tokio::time::sleep(Duration::from_millis(delay)).await;
		let Ok(response) = get(URL).query(&query).send().await.and_then(|r| r.error_for_status()) else {
			continue;
		};
		if let Ok(v) = response.json::<Value>().await {
			let c = &v["data"][0];
			if c["title"] == title && c["game_id"] == game && c["broadcaster_id"] == uid {
				return Ok(json!({"verified":true}));
			}
		}
	}
	Err("Twitch 更新後のタイトルとカテゴリーを確認できません。開始前に再確認してください")
}

#[cfg(all(test, feature = "voice-whisper"))]
mod tests {
	use super::*;
	#[test]
	fn separate_catalog_and_stale_revision() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("conf.game-prep.json");
		let old = load(&file).unwrap();
		let rev = old["revision"].as_str().unwrap();
		let catalog = json!({"version":1,"games":[{"name":"DUNGREED"}]});
		store(&file, rev, catalog.clone()).unwrap();
		assert!(store(&file, rev, json!({"version":1,"games":[]})).is_err());
		assert_eq!(load(&file).unwrap()["catalog"], catalog);
		assert!(load(&dir.path().join("other.game-prep.json")).unwrap()["catalog"].is_null());
	}
}
