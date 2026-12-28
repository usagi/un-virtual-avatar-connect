//! 配信者のチャンネルの題名・カテゴリー・タグと、チャネルポイントの報酬を読み書きする。
//!
//! 失敗の理由は、そのまま窓に出せる文で返す。

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::eventsub::{CustomRewardSummary, HELIX};
use super::oauth::{self, OAuthIdent, REWARDS_SCOPE};
use crate::SharedState;

/// Twitch の上限。
pub(crate) const MAX_TITLE: usize = 140;
pub(crate) const MAX_TAGS: usize = 10;
pub(crate) const MAX_TAG: usize = 25;
const MAX_REWARD_TITLE: usize = 45;
const MAX_REWARD_COST: u64 = 1_000_000_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Category {
	pub id: String,
	pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Info {
	pub title: String,
	pub category: Category,
	pub tags: Vec<String>,
}

/// 変えるところだけを持つ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Change {
	pub title: Option<String>,
	pub category: Option<Category>,
	pub tags: Option<Vec<String>>,
}

impl Change {
	fn body(&self) -> Value {
		let mut body = serde_json::Map::new();
		if let Some(title) = &self.title {
			body.insert("title".into(), json!(title));
		}
		if let Some(category) = &self.category {
			body.insert("game_id".into(), json!(category.id));
		}
		if let Some(tags) = &self.tags {
			body.insert("tags".into(), json!(tags));
		}
		Value::Object(body)
	}

	fn is_in(&self, now: &Info) -> bool {
		self.title.as_ref().is_none_or(|title| *title == now.title)
			&& self.category.as_ref().is_none_or(|category| category.id == now.category.id)
			&& self.tags.as_ref().is_none_or(|tags| same_tags(tags, &now.tags))
	}
}

/// Twitch は並びや大文字小文字を変えて返すことがある。
pub(crate) fn same_tags(a: &[String], b: &[String]) -> bool {
	let sorted = |tags: &[String]| {
		let mut tags: Vec<String> = tags.iter().map(|t| t.to_lowercase()).collect();
		tags.sort();
		tags
	};
	sorted(a) == sorted(b)
}

/// いましている配信。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Live {
	/// 1970年からのミリ秒。
	pub start: i64,
	pub title: String,
	pub category: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Clip {
	pub url: String,
	pub title: String,
	pub by: String,
	pub views: u64,
	/// 動画の中での始まりの秒。動画がまだ無い間は `None`。
	pub offset: Option<i64>,
	/// 元の動画。もう無ければ空。
	#[serde(skip)]
	pub video: String,
}

fn millis(value: &Value) -> Option<i64> {
	value.as_str()?.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
}

#[derive(Debug, Serialize)]
pub(crate) struct Reward {
	#[serde(flatten)]
	pub summary: CustomRewardSummary,
	/// U.N. Connect で作ったので、値段や一時停止を変えられる。
	pub mine: bool,
}

/// 報酬の作成と変更で受け取る項目。変更では、送られた項目だけを変える。
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RewardChange {
	pub title: Option<String>,
	pub cost: Option<u64>,
	pub prompt: Option<String>,
	pub is_user_input_required: Option<bool>,
	pub is_enabled: Option<bool>,
	pub is_paused: Option<bool>,
}

impl RewardChange {
	fn body(&self) -> Result<Value, String> {
		let mut body = serde_json::Map::new();
		if let Some(title) = self.title.as_deref().map(str::trim) {
			if !(1..=MAX_REWARD_TITLE).contains(&title.chars().count()) {
				return Err(format!("報酬の名前は1〜{MAX_REWARD_TITLE}文字で書いてください。"));
			}
			body.insert("title".into(), json!(title));
		}
		if let Some(cost) = self.cost {
			if !(1..=MAX_REWARD_COST).contains(&cost) {
				return Err("ポイントは1以上の数で書いてください。".into());
			}
			body.insert("cost".into(), json!(cost));
		}
		if let Some(prompt) = &self.prompt {
			body.insert("prompt".into(), json!(prompt.trim()));
		}
		for (key, value) in [("is_user_input_required", self.is_user_input_required), ("is_enabled", self.is_enabled), ("is_paused", self.is_paused)] {
			if let Some(value) = value {
				body.insert(key.into(), json!(value));
			}
		}
		Ok(Value::Object(body))
	}
}

/// 認証済みの、配信者のチャンネル。
pub(crate) struct Channel {
	http: reqwest::Client,
	base: String,
	client_id: String,
	token: String,
	id: String,
	/// アフィリエイトかパートナーで、チャネルポイントが使える。
	pub has_points: bool,
	/// 報酬を作ったり変えたりする許可がある。
	pub can_manage_rewards: bool,
}

impl Channel {
	pub async fn connect(state: &SharedState) -> Result<Self, String> {
		let twitch = state.read().await.twitch.clone().ok_or("先に、Twitch の名前を設定してください。")?;
		let es = twitch.eventsub.as_ref().ok_or("先に、Twitch の名前を設定してください。")?;
		let login = es
			.broadcaster_login
			.as_deref()
			.map(str::trim)
			.filter(|v| !v.is_empty())
			.unwrap_or(twitch.username.trim())
			.trim_start_matches('#')
			.to_lowercase();
		if login.is_empty() {
			return Err("先に、Twitch の名前を設定してください。".into());
		}
		let explicit = std::env::var("VAC_TWITCH_USER_ACCESS_TOKEN").ok().or_else(|| es.user_access_token.clone()).filter(|t| !t.trim().is_empty());
		let token = match explicit {
			Some(token) if oauth::validate_user_access_token(&token).await.is_ok() => token,
			_ => oauth::try_load_valid_token_for(&OAuthIdent::for_broadcaster(es)).await.ok_or("配信者として Twitch にログインしてください。")?,
		};
		let can_manage_rewards = oauth::validate_user_access_token_scopes(&token, REWARDS_SCOPE).await.is_ok();
		Self::open(oauth::endpoint(HELIX), oauth::resolve_twitch_client_id(es), token.trim().to_string(), &login, can_manage_rewards).await
	}

	async fn open(base: String, client_id: String, token: String, login: &str, can_manage_rewards: bool) -> Result<Self, String> {
		let http = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().map_err(|e| e.to_string())?;
		let mut channel = Self { http, base, client_id, token, id: String::new(), has_points: false, can_manage_rewards };
		// ログインした本人を引く。違うアカウントのチャンネルを書き換えない。
		let user = channel.call(Method::GET, "users", &[], None).await?;
		let user = &user["data"][0];
		if !user["login"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(login)) {
			return Err("ログインしている Twitch のアカウントが、配信者の名前と違います。".into());
		}
		channel.id = user["id"].as_str().ok_or("Twitch から配信者の番号を読めませんでした。")?.to_string();
		channel.has_points = matches!(user["broadcaster_type"].as_str(), Some("affiliate" | "partner"));
		Ok(channel)
	}

	async fn call(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value, String> {
		let mut request = self
			.http
			.request(method, format!("{}/{path}", self.base))
			.header("Client-Id", &self.client_id)
			.bearer_auth(&self.token)
			.query(query);
		if let Some(body) = body {
			request = request.json(body);
		}
		let response = request.send().await.map_err(|_| "Twitch につながりませんでした。")?;
		let status = response.status();
		let value: Value = response.json().await.unwrap_or(Value::Null);
		if status.is_success() {
			return Ok(value);
		}
		let message = value["message"].as_str().unwrap_or_default();
		log::warn!("《Twitch》 {path}: {status} {message}");
		Err(explain(status, message))
	}

	pub async fn info(&self) -> Result<Info, String> {
		let value = self.call(Method::GET, "channels", &[("broadcaster_id", &self.id)], None).await?;
		let data = &value["data"][0];
		let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
		if data["broadcaster_id"] != self.id.as_str() {
			return Err("Twitch から、いまの題名を読めませんでした。".into());
		}
		Ok(Info {
			title: text("title"),
			category: Category { id: text("game_id"), name: text("game_name") },
			tags: data["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect(),
		})
	}

	/// 書き換え、Twitch に反映されたことを読み直して確かめる。
	pub async fn change(&self, change: &Change) -> Result<(), String> {
		self.call(Method::PATCH, "channels", &[("broadcaster_id", &self.id)], Some(&change.body())).await?;
		for delay in [0, 450, 1100] {
			tokio::time::sleep(Duration::from_millis(delay)).await;
			if self.info().await.is_ok_and(|now| change.is_in(&now)) {
				return Ok(());
			}
		}
		Err("送りましたが、Twitch に反映されたことを確かめられませんでした。".into())
	}

	pub async fn live(&self) -> Result<Option<Live>, String> {
		let value = self.call(Method::GET, "streams", &[("user_id", &self.id)], None).await?;
		let data = &value["data"][0];
		let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
		Ok(millis(&data["started_at"]).map(|start| Live { start, title: text("title"), category: text("game_name") }))
	}

	/// `start` に始めた配信の動画。残す設定でないか、もう消えていれば `None`。
	pub async fn video(&self, start: i64) -> Result<Option<String>, String> {
		const NEAR: i64 = 10 * 60_000;
		let value = self.call(Method::GET, "videos", &[("user_id", &self.id), ("type", "archive"), ("first", "100")], None).await?;
		let videos = value["data"].as_array().into_iter().flatten();
		let near = videos.filter_map(|v| Some(((millis(&v["created_at"])? - start).abs(), v["id"].as_str()?)));
		Ok(near.filter(|(gap, _)| *gap < NEAR).min_by_key(|(gap, _)| *gap).map(|(_, id)| id.to_string()))
	}

	/// その間に作られたクリップを、配信の中の順で。
	pub async fn clips(&self, from: i64, to: i64) -> Result<Vec<Clip>, String> {
		let time = |ms: i64| jiff::Timestamp::from_millisecond(ms).map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default();
		let (from, to) = (time(from), time(to));
		let query = [("broadcaster_id", self.id.as_str()), ("started_at", &from), ("ended_at", &to), ("first", "100")];
		let value = self.call(Method::GET, "clips", &query, None).await?;
		let text = |clip: &Value, key: &str| clip[key].as_str().unwrap_or_default().to_string();
		let clips = value["data"].as_array().into_iter().flatten().map(|clip| Clip {
			url: text(clip, "url"),
			title: text(clip, "title"),
			by: text(clip, "creator_name"),
			views: clip["view_count"].as_u64().unwrap_or(0),
			offset: clip["vod_offset"].as_i64(),
			video: text(clip, "video_id"),
		});
		let mut clips: Vec<Clip> = clips.collect();
		clips.sort_by_key(|clip| clip.offset.unwrap_or(i64::MAX));
		Ok(clips)
	}

	pub async fn search(&self, query: &str) -> Result<Vec<Category>, String> {
		let value = self.call(Method::GET, "search/categories", &[("query", query), ("first", "8")], None).await?;
		serde_json::from_value(value["data"].clone()).map_err(|_| "Twitch の返事を読めませんでした。".into())
	}

	pub async fn rewards(&self) -> Result<Vec<Reward>, String> {
		if !self.has_points {
			return Ok(Vec::new());
		}
		let read = async |mine: &str| -> Result<Vec<CustomRewardSummary>, String> {
			let value = self
				.call(Method::GET, "channel_points/custom_rewards", &[("broadcaster_id", &self.id), ("only_manageable_rewards", mine)], None)
				.await?;
			serde_json::from_value(value["data"].clone()).map_err(|_| "Twitch の返事を読めませんでした。".into())
		};
		let mine: Vec<String> = read("true").await?.into_iter().map(|r| r.id).collect();
		Ok(read("false").await?.into_iter().map(|summary| Reward { mine: mine.contains(&summary.id), summary }).collect())
	}

	pub async fn create_reward(&self, reward: &RewardChange) -> Result<(), String> {
		if reward.title.is_none() || reward.cost.is_none() {
			return Err("報酬の名前とポイントを書いてください。".into());
		}
		self.reward_call(Method::POST, &[], &reward.body()?).await
	}

	pub async fn change_reward(&self, id: &str, change: &RewardChange) -> Result<(), String> {
		self.reward_call(Method::PATCH, &[("id", id)], &change.body()?).await
	}

	async fn reward_call(&self, method: Method, query: &[(&str, &str)], body: &Value) -> Result<(), String> {
		if !self.has_points {
			return Err("チャネルポイントは、アフィリエイトかパートナーになると使えます。".into());
		}
		if !self.can_manage_rewards {
			return Err("報酬を変える許可が、まだありません。もう一度ログインしてください。".into());
		}
		let mut all = vec![("broadcaster_id", self.id.as_str())];
		all.extend_from_slice(query);
		self.call(method, "channel_points/custom_rewards", &all, Some(body)).await.map(|_| ())
	}
}

fn explain(status: StatusCode, message: &str) -> String {
	let has = |needle: &str| message.to_ascii_lowercase().replace('_', " ").contains(needle);
	match status {
		_ if has("duplicate reward") => "同じ名前の報酬が、もうあります。".into(),
		_ if has("too many rewards") => "報酬は、合わせて50個までです。Twitch の画面で減らしてください。".into(),
		_ if has("automod") => "Twitch に、使えない言葉だと断られました。".into(),
		StatusCode::UNAUTHORIZED => "Twitch に断られました。もう一度ログインしてください。".into(),
		StatusCode::FORBIDDEN => "Twitch に断られました。この報酬やチャンネルを変える許可がありません。".into(),
		StatusCode::TOO_MANY_REQUESTS => "Twitch が混み合っています。少し待ってから、もう一度お試しください。".into(),
		_ if message.is_empty() => format!("Twitch に断られました（{}）。", status.as_u16()),
		_ => format!("Twitch に断られました（{}）: {message}", status.as_u16()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use actix_web::{web, App, HttpRequest, HttpResponse, HttpServer};
	use std::sync::{Arc, Mutex};

	/// 受け取った要求を記録する、Twitch の代わり。
	struct Fake {
		seen: Mutex<Vec<(String, String, Value)>>,
		title: Mutex<Value>,
		sticks: bool,
	}

	async fn answer(req: HttpRequest, body: web::Bytes, fake: web::Data<Arc<Fake>>) -> HttpResponse {
		let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
		let (method, path, query) = (req.method().as_str().to_string(), req.path().to_string(), req.query_string().to_string());
		fake.seen.lock().unwrap().push((format!("{method} {path}"), query.clone(), body.clone()));
		match (method.as_str(), path.as_str()) {
			("GET", "/users") => HttpResponse::Ok().json(json!({"data":[{"id":"7","login":"usagi","broadcaster_type":"affiliate"}]})),
			("GET", "/channels") => HttpResponse::Ok().json(json!({"data":[fake.title.lock().unwrap().clone()]})),
			("PATCH", "/channels") => {
				if fake.sticks {
					let mut now = fake.title.lock().unwrap();
					for (k, v) in body.as_object().unwrap() {
						now[k] = v.clone();
					}
				}
				HttpResponse::NoContent().finish()
			}
			("GET", "/channel_points/custom_rewards") => {
				let all = [json!({"id":"a","title":"ズーム","cost":100}), json!({"id":"b","title":"水を飲む","cost":50})];
				let data = if query.contains("only_manageable_rewards=true") { &all[..1] } else { &all[..] };
				HttpResponse::Ok().json(json!({"data":data}))
			}
			("GET", "/streams") => HttpResponse::Ok().json(json!({"data":[{"started_at":"2026-12-26T12:00:00Z","title":"洞窟","game_name":"Minecraft"}]})),
			("GET", "/videos") => HttpResponse::Ok().json(json!({"data":[{"id":"v1","created_at":"2026-12-26T11:52:00Z"},{"id":"v2","created_at":"2026-12-26T12:00:04Z"}]})),
			("GET", "/clips") => HttpResponse::Ok().json(json!({"data":[{"title":"まだ","vod_offset":null},{"title":"後","vod_offset":90},{"title":"先","vod_offset":10}]})),
			("POST", _) => HttpResponse::BadRequest().json(json!({"message":"CREATE_CUSTOM_REWARD_DUPLICATE_REWARD"})),
			_ => HttpResponse::Ok().json(json!({"data":[]})),
		}
	}

	async fn channel(sticks: bool, login: &str) -> (Result<Channel, String>, Arc<Fake>) {
		let title = json!({"broadcaster_id":"7","title":"昨日","game_id":"1","game_name":"雑談","tags":["日本語"]});
		let fake = Arc::new(Fake { seen: Mutex::default(), title: Mutex::new(title), sticks });
		let data = web::Data::new(fake.clone());
		let server = HttpServer::new(move || App::new().app_data(data.clone()).default_service(web::to(answer))).workers(1).bind(("127.0.0.1", 0)).unwrap();
		let base = format!("http://{}", server.addrs()[0]);
		actix_web::rt::spawn(server.run());
		(Channel::open(base, "client".into(), "token".into(), login, true).await, fake)
	}

	#[actix_web::test]
	async fn the_video_nearest_to_the_start_is_chosen_and_clips_follow_the_stream() {
		let (channel, fake) = channel(true, "usagi").await;
		let channel = channel.unwrap();
		let start = millis(&json!("2026-12-26T12:00:00Z")).unwrap();
		let live = Live { start, title: "洞窟".into(), category: "Minecraft".into() };
		assert_eq!(channel.live().await, Ok(Some(live)));
		assert_eq!(channel.video(start).await, Ok(Some("v2".into())));
		assert_eq!(channel.video(start + 3 * 60 * 60_000).await, Ok(None));
		let clips = channel.clips(start, start + 60_000).await.unwrap();
		assert_eq!(clips.iter().map(|c| (c.title.as_str(), c.offset)).collect::<Vec<_>>(), [("先", Some(10)), ("後", Some(90)), ("まだ", None)]);
		let seen = fake.seen.lock().unwrap();
		assert!(seen.last().unwrap().1.contains("started_at=2026-12-26T12%3A00%3A00Z&ended_at=2026-12-26T12%3A01%3A00Z"), "{seen:?}");
	}

	#[actix_web::test]
	async fn only_the_chosen_parts_are_sent_and_the_result_is_read_back() {
		let (channel, fake) = channel(true, "Usagi").await;
		let channel = channel.unwrap();
		let change = Change { title: Some("今日".into()), tags: Some(vec!["Game".into(), "日本語".into()]), category: None };
		channel.change(&change).await.unwrap();
		let seen = fake.seen.lock().unwrap();
		let patch = seen.iter().find(|(what, _, _)| what == "PATCH /channels").unwrap();
		assert_eq!(patch.1, "broadcaster_id=7");
		assert_eq!(patch.2, json!({"title":"今日","tags":["Game","日本語"]}));
	}

	#[actix_web::test]
	async fn a_change_that_does_not_stick_is_reported() {
		let (channel, _) = channel(false, "usagi").await;
		let change = Change { title: Some("今日".into()), ..Change::default() };
		assert!(channel.unwrap().change(&change).await.unwrap_err().contains("確かめられません"));
	}

	#[actix_web::test]
	async fn another_account_is_never_written_to() {
		assert!(channel(true, "neko").await.0.is_err());
	}

	#[actix_web::test]
	async fn rewards_know_whether_they_can_be_changed_here() {
		let (channel, fake) = channel(true, "usagi").await;
		let channel = channel.unwrap();
		let mine: Vec<bool> = channel.rewards().await.unwrap().iter().map(|r| r.mine).collect();
		assert_eq!(mine, [true, false]);
		channel.change_reward("a", &RewardChange { is_paused: Some(true), ..RewardChange::default() }).await.unwrap();
		assert_eq!(fake.seen.lock().unwrap().last().unwrap().2, json!({"is_paused":true}));
		let new = RewardChange { title: Some("ズーム".into()), cost: Some(1), ..RewardChange::default() };
		assert_eq!(channel.create_reward(&new).await.unwrap_err(), "同じ名前の報酬が、もうあります。");
		assert!(channel.create_reward(&RewardChange { cost: Some(0), ..new }).await.unwrap_err().contains("1以上"));
	}
}
