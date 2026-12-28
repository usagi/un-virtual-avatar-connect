//! ChatGPT のプランで AI を使うためのログインと、その送り方。
//!
//! 仕様: <https://developers.openai.com/siwc/token-sharing-open-source>
//!
//! 券とログイン用の URL はログに出さない。更新用の券は1回しか使えないので、更新は1つずつ行う。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::openai_responses::types::request::{CreateResponseRequest, Tool, ToolChoice, ToolChoiceMode, NamedToolChoice};

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE_URL: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
const REVOKE_URL: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const JWKS_URL: &str = "https://auth.openai.com/.well-known/jwks.json";
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const MODELS_URL: &str = "https://api.openai.com/v1/models";
const RESOURCE: &str = "https://api.openai.com/v1";
/// はじめて登録する時だけ使う番号。登録が済むと、利用者ごとの番号が返る。
const NEW_CLIENT: &str = "dynamic_agent_client";
const APP_NAME: &str = "U.N. Connect";
const CALLBACK: &str = "/auth/callback";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// 道具は、名前の付いた組に入れて渡す決まり。
const TOOLS: &str = "vac";

const LOGIN_PATIENCE: Duration = Duration::from_secs(600);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// 期限のこれだけ前に更新する(秒)。
const EARLY: i64 = 300;
const FILE_ENV: &str = "VAC_CHATGPT_LOGIN_FILE";

/// 開発用のビルドだけ、`VAC_TEST_OPENAI` の代わりの相手へ向けられる。配布版では常に本物。
fn endpoint(real: &str) -> String {
	#[cfg(debug_assertions)]
	if let Some(fake) = test_host() {
		let path = real.split_once("://").and_then(|(_, rest)| rest.split_once('/')).map_or("", |(_, path)| path);
		return format!("http://{fake}/{path}");
	}
	real.to_string()
}

#[cfg(debug_assertions)]
fn test_host() -> Option<String> {
	std::env::var("VAC_TEST_OPENAI").ok()
}

pub(crate) fn responses_url() -> String {
	endpoint(RESPONSES_URL)
}

/// 使えない訳。画面が言葉を選べるよう、名前で分ける。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginError {
	#[error("ChatGPT にログインしていません")]
	SignedOut,
	#[error("ChatGPT のログインの期限が切れました")]
	Expired,
	#[error("ChatGPT のプランを使う許可がありません")]
	NoPlan,
	#[error("ChatGPT のログインを取りやめました")]
	Declined,
	#[error("前と違う ChatGPT のアカウントです")]
	OtherAccount,
	#[error("ChatGPT のログインが時間切れになりました")]
	TimedOut,
	#[error("ChatGPT のログイン先と通信できません")]
	Network,
	#[error("ChatGPT のログインを確かめられませんでした")]
	Rejected,
	#[error("ChatGPT のログインを保存・読み込みできません")]
	Storage,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Store {
	/// この PC の印。人を示す物は入れない。
	#[serde(default)]
	ext_agent_host_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	account: Option<Account>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Account {
	client_id: String,
	issuer: String,
	subject: String,
	#[serde(default)]
	email: String,
	#[serde(default)]
	scopes: Vec<String>,
	/// 次のログインで、同じアカウントを示すためだけに使う。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	id_token: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	tokens: Option<Tokens>,
	/// 自分でログアウトしたのではなく、使えなくなった。
	#[serde(default)]
	expired: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Tokens {
	access_token: String,
	refresh_token: String,
	/// Unix 秒。
	expires_at: i64,
}

#[derive(Deserialize)]
struct TokenAnswer {
	access_token: String,
	refresh_token: Option<String>,
	id_token: Option<String>,
	#[serde(default)]
	expires_in: Option<i64>,
	scope: Option<String>,
}

impl Account {
	fn may_use_plan(&self) -> bool {
		self.scopes.iter().any(|s| s == PLAN_SCOPE)
	}
}

fn now() -> i64 {
	jiff::Timestamp::now().as_second()
}

fn store_path() -> Result<PathBuf> {
	if let Some(path) = std::env::var_os(FILE_ENV).filter(|p| !p.is_empty()) {
		return Ok(path.into());
	}
	let base = dirs::config_dir().context("OS の設定ディレクトリを取得できませんでした")?;
	Ok(base.join("virtual-avatar-connect").join("chatgpt-login.json"))
}

fn load(path: &Path) -> Result<Store> {
	match std::fs::read(path) {
		Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| anyhow!("ChatGPT のログインの記録が壊れています")),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
		Err(e) => Err(e).context("ChatGPT のログインの記録を読めません"),
	}
}

fn save(path: &Path, store: &Store) -> Result<()> {
	let next = path.with_extension("json.new");
	let mut options = std::fs::OpenOptions::new();
	options.write(true).create(true).truncate(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	let mut file = options.open(&next)?;
	file.write_all(&serde_json::to_vec_pretty(store)?)?;
	file.sync_all()?;
	drop(file);
	std::fs::rename(&next, path).context("ChatGPT のログインを保存できません")
}

/// 記録を読み書きする間の順番。同じ PC で動く、ほかの本体とも取り合わない。
struct Turn {
	path: PathBuf,
	_here: tokio::sync::MutexGuard<'static, ()>,
	_everywhere: std::fs::File,
}

async fn turn() -> Result<Turn> {
	static HERE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
	let here = HERE.lock().await;
	let path = store_path()?;
	let lock = path.with_extension("lock");
	let file = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
		if let Some(dir) = lock.parent() {
			std::fs::create_dir_all(dir)?;
		}
		let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(lock)?;
		file.lock()?;
		Ok(file)
	})
	.await??;
	Ok(Turn { path, _here: here, _everywhere: file })
}

fn http() -> Result<reqwest::Client> {
	Ok(reqwest::Client::builder().timeout(REQUEST_TIMEOUT).redirect(reqwest::redirect::Policy::none()).build()?)
}

fn random() -> [u8; 32] {
	rand::random()
}

/// UUID v4 を `urn:uuid:` で書いた、この PC の印。
fn new_host_id() -> String {
	let mut b: [u8; 16] = rand::random();
	b[6] = b[6] & 0x0f | 0x40;
	b[8] = b[8] & 0x3f | 0x80;
	let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
	format!("urn:uuid:{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

// ---- 券 ----

/// 要求に付ける券。`refused` は、いま断られた券。
pub(crate) async fn token(refused: Option<String>) -> Result<String, LoginError> {
	// 途中で要求が取り消されても、更新した券の保存までは終える。
	tokio::spawn(async move { token_in_turn(refused.as_deref()).await }).await.unwrap_or(Err(LoginError::Storage))
}

async fn token_in_turn(refused: Option<&str>) -> Result<String, LoginError> {
	let storage = |e: anyhow::Error| {
		log::error!("ChatGPT のログイン: {e:#}");
		LoginError::Storage
	};
	let turn = turn().await.map_err(storage)?;
	let mut store = load(&turn.path).map_err(storage)?;
	let account = store.account.as_mut().ok_or(LoginError::SignedOut)?;
	let gone = if account.expired { LoginError::Expired } else { LoginError::SignedOut };
	let tokens = account.tokens.clone().ok_or(gone)?;
	if !account.may_use_plan() {
		return Err(LoginError::NoPlan);
	}
	let turned_down = refused == Some(tokens.access_token.as_str());
	if !turned_down && tokens.expires_at - EARLY > now() {
		return Ok(tokens.access_token);
	}
	let form = [
		("grant_type", "refresh_token"),
		("client_id", account.client_id.as_str()),
		("refresh_token", tokens.refresh_token.as_str()),
		("resource", RESOURCE),
	];
	match ask_token(&form).await {
		Ok(answer) => {
			account.tokens = Some(Tokens {
				expires_at: now() + answer.expires_in.unwrap_or(3600),
				refresh_token: answer.refresh_token.unwrap_or(tokens.refresh_token),
				access_token: answer.access_token.clone(),
			});
			if let Some(scope) = answer.scope {
				account.scopes = scope.split_whitespace().map(str::to_string).collect();
			}
			save(&turn.path, &store).map_err(storage)?;
			Ok(answer.access_token)
		}
		Err(TokenFailure::Dead(code)) => {
			log::warn!("ChatGPT のログインを更新できません: {code}");
			(account.tokens, account.expired) = (None, true);
			save(&turn.path, &store).map_err(storage)?;
			Err(LoginError::Expired)
		}
		// 期限が残っていれば、更新は次に回す。
		Err(TokenFailure::Later) if !turned_down && tokens.expires_at > now() => Ok(tokens.access_token),
		Err(TokenFailure::Later) => Err(LoginError::Network),
		Err(TokenFailure::Refused(code)) => {
			log::error!("ChatGPT のログインの更新を断られました: {code}");
			Err(LoginError::Rejected)
		}
	}
}

enum TokenFailure {
	/// この券はもう使えない。
	Dead(String),
	/// 通信か、相手の一時的な都合。
	Later,
	Refused(String),
}

async fn ask_token(form: &[(&str, &str)]) -> Result<TokenAnswer, TokenFailure> {
	let body = serde_urlencoded::to_string(form).map_err(|_| TokenFailure::Refused("encode".into()))?;
	let sent = http()
		.map_err(|_| TokenFailure::Later)?
		.post(endpoint(TOKEN_URL))
		.header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
		.body(body)
		.send()
		.await;
	let response = sent.map_err(|_| TokenFailure::Later)?;
	let status = response.status();
	if status.is_success() {
		return response.json().await.map_err(|_| TokenFailure::Refused("unreadable answer".into()));
	}
	if status.is_server_error() || status.as_u16() == 429 {
		return Err(TokenFailure::Later);
	}
	let answer: Value = response.json().await.unwrap_or_default();
	// `error` は文字のことも、`code` を持つ組のこともある。
	let code = answer["error"].as_str().or_else(|| answer["error"]["code"].as_str()).or_else(|| answer["code"].as_str());
	let code = code.and_then(super::failure_diagnostic::plain_code).unwrap_or_else(|| status.as_u16().to_string());
	let dead = ["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused"];
	Err(if dead.contains(&code.as_str()) { TokenFailure::Dead(code) } else { TokenFailure::Refused(code) })
}

// ---- ログイン ----

#[derive(Default)]
struct Session {
	waiting: Option<tokio::task::AbortHandle>,
	/// 何回目のログインか。取り替えられた古い係に、新しい状態を書かせない。
	round: u64,
	failed: Option<LoginError>,
}

fn session() -> MutexGuard<'static, Session> {
	static SESSION: Mutex<Session> = Mutex::new(Session { waiting: None, round: 0, failed: None });
	SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
	/// `signed_out` / `waiting` / `ready` / `no_plan` / `expired`
	pub state: &'static str,
	/// 画面を配信に映しても困らないよう、名前の途中を伏せたもの。
	pub account: Option<String>,
	/// 直前のログインがうまくいかなかった訳。
	pub error: Option<LoginError>,
}

fn status_of(store: &Store, waiting: bool, error: Option<LoginError>) -> Status {
	let account = store.account.as_ref();
	let state = match account {
		_ if waiting => "waiting",
		Some(a) if a.tokens.is_some() && a.may_use_plan() => "ready",
		Some(a) if a.tokens.is_some() => "no_plan",
		Some(a) if a.expired => "expired",
		_ => "signed_out",
	};
	Status { state, account: account.map(|a| masked(&a.email)).filter(|m| !m.is_empty()), error }
}

fn masked(email: &str) -> String {
	let Some((name, host)) = email.split_once('@') else { return String::new() };
	let head: String = name.chars().take(2).collect();
	format!("{head}…@{host}")
}

pub fn status() -> Result<Status> {
	let store = load(&store_path()?)?;
	let session = session();
	Ok(status_of(&store, session.waiting.is_some(), session.failed))
}

/// ログイン済みで、プランを使う許可もあるか。
pub(crate) fn ready() -> bool {
	store_path().and_then(|path| load(&path)).is_ok_and(|store| status_of(&store, false, None).state == "ready")
}

/// 1回のログインで使う、使い捨ての値。
struct Attempt {
	state: String,
	nonce: String,
	verifier: String,
	redirect: String,
	/// 前に登録した相手。はじめてか、別のアカウントにする時は無い。
	known: Option<Account>,
}

impl Attempt {
	fn new(port: u16, known: Option<Account>) -> Self {
		let once = || B64.encode(random());
		Self { state: once(), nonce: once(), verifier: once(), redirect: format!("http://127.0.0.1:{port}{CALLBACK}"), known }
	}

	fn url(&self, host_id: &str) -> Result<String> {
		let challenge = B64.encode(Sha256::digest(self.verifier.as_bytes()));
		let mut query = vec![
			("client_id", self.known.as_ref().map_or(NEW_CLIENT, |a| a.client_id.as_str())),
			("ext_agent_host_id", host_id),
			("response_type", "code"),
			("redirect_uri", &self.redirect),
			("scope", SCOPES),
			("resource", RESOURCE),
			("state", &self.state),
			("nonce", &self.nonce),
			("code_challenge_method", "S256"),
			("code_challenge", &challenge),
		];
		match &self.known {
			None => query.push(("agent_name_hint", APP_NAME)),
			Some(account) => {
				if let Some(id_token) = &account.id_token {
					query.push(("id_token_hint", id_token));
				}
				if !account.email.is_empty() {
					query.push(("login_hint", &account.email));
				}
				// 前にプランの利用を断っていたら、もう一度たずねてもらう。
				if !account.may_use_plan() {
					query.push(("prompt", "consent"));
				}
			}
		}
		Ok(format!("{}?{}", endpoint(AUTHORIZE_URL), serde_urlencoded::to_string(query)?))
	}
}

/// ブラウザーでログインを始める。`another` なら、別のアカウントとして登録し直す。
pub async fn start(another: bool) -> Result<()> {
	let (host_id, known) = {
		let turn = turn().await?;
		let mut store = load(&turn.path)?;
		if store.ext_agent_host_id.is_empty() {
			store.ext_agent_host_id = new_host_id();
			save(&turn.path, &store)?;
		}
		(store.ext_agent_host_id, store.account.filter(|_| !another))
	};
	let listener = TcpListener::bind(("127.0.0.1", 0)).await.context("ログインの返事を受け取る口を開けません")?;
	let attempt = Attempt::new(listener.local_addr()?.port(), known);
	let url = attempt.url(&host_id)?;
	{
		let mut session = session();
		if let Some(old) = session.waiting.take() {
			old.abort();
		}
		session.round += 1;
		session.failed = None;
		let round = session.round;
		let task = tokio::spawn(async move {
			let result = tokio::time::timeout(LOGIN_PATIENCE, receive(listener, &attempt)).await.unwrap_or(Err(LoginError::TimedOut));
			let mut session = self::session();
			if session.round == round {
				session.waiting = None;
				session.failed = result.err();
			}
		});
		session.waiting = Some(task.abort_handle());
	}
	open(url);
	Ok(())
}

/// 使った量と上限を確かめる、ChatGPT の画面を開く。
pub fn open_usage() {
	open(endpoint("https://chatgpt.com/settings/usage"));
}

fn open(url: String) {
	// 試験では、利用者のブラウザーを開かずに、自分でたどる。
	#[cfg(debug_assertions)]
	if test_host().is_some() {
		tokio::spawn(async move { reqwest::get(url).await.map(drop) });
		return;
	}
	if webbrowser::open(&url).is_err() {
		log::error!("ChatGPT のログイン: ブラウザーを開けません");
	}
}

async fn receive(listener: TcpListener, attempt: &Attempt) -> Result<(), LoginError> {
	loop {
		let Ok((mut stream, _)) = listener.accept().await else { continue };
		let Some(query) = read_query(&mut stream).await else {
			reply(&mut stream, "404 Not Found", "").await;
			continue;
		};
		let get = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
		// 自分が始めたログインの返事でなければ、待ち続ける。
		if get("state") != Some(attempt.state.as_str()) || get("iss").is_some_and(|iss| iss != ISSUER) {
			reply(&mut stream, "400 Bad Request", "").await;
			continue;
		}
		let result = match (get("error"), get("code")) {
			(Some("access_denied"), _) => Err(LoginError::Declined),
			(None, Some(code)) => finish(attempt, code, get("client_id")).await,
			_ => Err(LoginError::Rejected),
		};
		let (ja, en) = match &result {
			Ok(()) => ("ログインできました。この画面を閉じて、U.N. Connect へ戻ってください。", "You are signed in. Close this page and return to U.N. Connect."),
			Err(_) => ("ログインできませんでした。U.N. Connect へ戻ってください。", "Sign-in did not finish. Return to U.N. Connect."),
		};
		reply(&mut stream, "200 OK", &format!("<p>{ja}</p><p lang=\"en\">{en}</p>")).await;
		return result;
	}
}

/// ログインの返事なら、その中身。
async fn read_query(stream: &mut TcpStream) -> Option<Vec<(String, String)>> {
	let mut head = Vec::new();
	let read = async {
		let mut part = [0u8; 2048];
		while !head.windows(4).any(|w| w == b"\r\n\r\n") {
			let n = stream.read(&mut part).await.ok().filter(|n| *n > 0)?;
			head.extend_from_slice(&part[..n]);
			if head.len() > 32 * 1024 {
				return None;
			}
		}
		Some(())
	};
	tokio::time::timeout(Duration::from_secs(5), read).await.ok()??;
	callback_query(std::str::from_utf8(&head).ok()?)
}

fn callback_query(head: &str) -> Option<Vec<(String, String)>> {
	let target = head.strip_prefix("GET ")?.split(' ').next()?;
	let (path, query) = target.split_once('?')?;
	if path != CALLBACK {
		return None;
	}
	serde_urlencoded::from_str(query).ok()
}

async fn reply(stream: &mut TcpStream, status: &str, body: &str) {
	let page = format!("<!doctype html><meta charset=\"utf-8\"><title>U.N. Connect</title><body style=\"font:16px system-ui;margin:15vh auto;max-width:32em;padding:0 1em\">{body}");
	let text = format!(
		"HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
		page.len()
	);
	let _ = tokio::time::timeout(Duration::from_secs(5), stream.write_all(text.as_bytes())).await;
	let _ = stream.shutdown().await;
}

async fn finish(attempt: &Attempt, code: &str, issued: Option<&str>) -> Result<(), LoginError> {
	let rejected = |e: anyhow::Error| {
		log::error!("ChatGPT のログイン: {e:#}");
		LoginError::Rejected
	};
	let client_id = match (&attempt.known, issued) {
		(None, Some(id)) if id != NEW_CLIENT && !id.is_empty() => id,
		(Some(known), None) => &known.client_id,
		(Some(known), Some(id)) if id == known.client_id => id,
		_ => return Err(rejected(anyhow!("登録の番号が返ってきません"))),
	};
	let form = [
		("grant_type", "authorization_code"),
		("client_id", client_id),
		("code", code),
		("code_verifier", attempt.verifier.as_str()),
		("redirect_uri", attempt.redirect.as_str()),
		("resource", RESOURCE),
	];
	let answer = ask_token(&form).await.map_err(|e| match e {
		TokenFailure::Later => LoginError::Network,
		TokenFailure::Dead(code) | TokenFailure::Refused(code) => rejected(anyhow!("券をもらえません: {code}")),
	})?;
	let id_token = answer.id_token.ok_or_else(|| rejected(anyhow!("本人の証明が返ってきません")))?;
	let keys = fetch_keys().await.map_err(|_| LoginError::Network)?;
	let person = verify(&id_token, &keys, client_id, &attempt.nonce, now()).map_err(rejected)?;
	if attempt.known.as_ref().is_some_and(|known| known.subject != person.sub) {
		return Err(LoginError::OtherAccount);
	}
	let account = Account {
		client_id: client_id.to_string(),
		issuer: ISSUER.to_string(),
		subject: person.sub,
		email: person.email,
		scopes: answer.scope.unwrap_or_default().split_whitespace().map(str::to_string).collect(),
		id_token: Some(id_token),
		tokens: Some(Tokens {
			access_token: answer.access_token,
			refresh_token: answer.refresh_token.unwrap_or_default(),
			expires_at: now() + answer.expires_in.unwrap_or(3600),
		}),
		expired: false,
	};
	let allowed = account.may_use_plan();
	let old = {
		let keep = async {
			let turn = turn().await?;
			let mut store = load(&turn.path)?;
			let old = store.account.replace(account);
			save(&turn.path, &store)?;
			anyhow::Ok(old)
		};
		keep.await.map_err(|e| {
			log::error!("ChatGPT のログイン: {e:#}");
			LoginError::Storage
		})?
	};
	// 別のアカウントに替えたら、前の券は残さない。
	if let Some(old) = old.filter(|old| old.client_id != client_id) {
		revoke(&old).await;
	}
	if allowed { Ok(()) } else { Err(LoginError::NoPlan) }
}

/// 券を無効にできたか。
async fn revoke(account: &Account) -> bool {
	let Some(tokens) = &account.tokens else { return true };
	let form = [("token", tokens.refresh_token.as_str()), ("token_type_hint", "refresh_token"), ("client_id", account.client_id.as_str())];
	let (Ok(body), Ok(http)) = (serde_urlencoded::to_string(form), http()) else { return false };
	for wait in [0, 500, 1500] {
		tokio::time::sleep(Duration::from_millis(wait)).await;
		let sent = http.post(endpoint(REVOKE_URL)).header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(body.clone()).send().await;
		match sent {
			Ok(response) if response.status().is_success() => return true,
			Ok(response) if !response.status().is_server_error() => return false,
			_ => {}
		}
	}
	false
}

/// ログアウトする。相手側でも無効にできたかを返す。登録の番号は、次に同じアカウントで使う。
pub async fn sign_out() -> Result<bool> {
	{
		let mut session = session();
		if let Some(waiting) = session.waiting.take() {
			waiting.abort();
		}
		session.round += 1;
		session.failed = None;
	}
	let turn = turn().await?;
	let mut store = load(&turn.path)?;
	let Some(account) = &mut store.account else { return Ok(true) };
	let confirmed = revoke(account).await;
	(account.tokens, account.id_token, account.expired) = (None, None, false);
	save(&turn.path, &store)?;
	Ok(confirmed)
}

// ---- 本人の証明 ----

#[derive(Deserialize)]
struct Keys {
	keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
	#[serde(default)]
	kid: String,
	#[serde(default)]
	n: String,
	#[serde(default)]
	e: String,
}

#[derive(Debug, Deserialize)]
struct Person {
	iss: String,
	sub: String,
	aud: Value,
	exp: i64,
	#[serde(default)]
	nonce: String,
	#[serde(default)]
	email: String,
}

async fn fetch_keys() -> Result<Keys> {
	Ok(http()?.get(endpoint(JWKS_URL)).send().await?.error_for_status()?.json().await?)
}

fn verify(id_token: &str, keys: &Keys, client_id: &str, nonce: &str, now: i64) -> Result<Person> {
	let mut parts = id_token.split('.');
	let (Some(head), Some(body), Some(sign), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
		return Err(anyhow!("証明の形が違います"));
	};
	let header: Value = serde_json::from_slice(&B64.decode(head)?)?;
	ensure!(header["alg"] == "RS256", "証明の署名の種類が違います");
	let key = keys.keys.iter().find(|k| Some(k.kid.as_str()) == header["kid"].as_str()).context("証明の鍵が見つかりません")?;
	let key = ring::signature::RsaPublicKeyComponents { n: B64.decode(&key.n)?, e: B64.decode(&key.e)? };
	let signed = &id_token.as_bytes()[..head.len() + 1 + body.len()];
	key.verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, signed, &B64.decode(sign)?).map_err(|_| anyhow!("証明の署名が合いません"))?;
	let person: Person = serde_json::from_slice(&B64.decode(body)?)?;
	let ours = person.aud == client_id || person.aud.as_array().is_some_and(|list| list.iter().any(|a| a == client_id));
	ensure!(person.iss == ISSUER, "証明の発行元が違います");
	ensure!(ours, "証明の宛先が違います");
	ensure!(person.exp > now - 60, "証明の期限が切れています");
	ensure!(person.nonce == nonce, "証明が今回のログインの物ではありません");
	Ok(person)
}

// ---- 使えるモデル ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Model {
	pub id: String,
	pub name: String,
}

pub async fn models() -> Result<Vec<Model>, LoginError> {
	let token = token(None).await?;
	let ask = async { anyhow::Ok(http()?.get(endpoint(MODELS_URL)).bearer_auth(token).send().await?.error_for_status()?.json::<Value>().await?) };
	let list = ask.await.map_err(|e| {
		log::warn!("ChatGPT のモデルの一覧を読めません: {}", e.root_cause());
		LoginError::Network
	})?;
	Ok(listed(&list))
}

fn listed(list: &Value) -> Vec<Model> {
	let shown = list["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list");
	shown
		.filter_map(|m| {
			let id = m["slug"].as_str()?.to_string();
			Some(Model { name: m["display_name"].as_str().unwrap_or(&id).to_string(), id })
		})
		.collect()
}

// ---- 送り方 ----

/// プランの経路が受け取る形にした要求。受け取れない指定は外す。
pub(crate) fn body(request: &CreateResponseRequest) -> Result<Value, String> {
	let mut request = request.clone();
	(request.store, request.stream) = (Some(false), Some(true));
	(request.max_output_tokens, request.temperature, request.top_p) = (None, None, None);
	(request.metadata, request.previous_response_id) = (None, None);

	let mut tools = request.tools.take().unwrap_or_default();
	let mode = match request.tool_choice.take() {
		Some(ToolChoice::Allowed(allowed)) => {
			tools.retain(|t| allowed.tools.iter().any(|a| a.name.as_deref().unwrap_or(&a.kind) == t.name()));
			Some(allowed.mode)
		}
		Some(ToolChoice::Named(NamedToolChoice::Function { name } | NamedToolChoice::Custom { name })) => {
			tools.retain(|t| t.name() == name);
			Some(ToolChoiceMode::Required)
		}
		Some(ToolChoice::Mode(mode)) => Some(mode),
		None => None,
	};
	if mode == Some(ToolChoiceMode::None) {
		tools.clear();
	}
	if let Some(tool) = tools.iter().find(|t| matches!(t, Tool::FileSearch { .. } | Tool::CodeInterpreter { .. })) {
		return Err(format!("ChatGPT のプランでは {} を使えません", tool.name()));
	}
	let (ours, hosted): (Vec<_>, Vec<_>) = tools.into_iter().partition(Tool::is_locally_dispatched);
	let mut body = serde_json::to_value(&request).map_err(|e| e.to_string())?;
	if ours.is_empty() && hosted.is_empty() {
		body.as_object_mut().map(|b| b.remove("parallel_tool_calls"));
	} else {
		let mut list: Vec<Value> = hosted.iter().map(|t| json!(t)).collect();
		if !ours.is_empty() {
			list.push(json!({"type": "namespace", "name": TOOLS, "description": "Tools of this app.", "tools": ours}));
		}
		body["tools"] = json!(list);
		if let Some(mode) = mode {
			body["tool_choice"] = json!(mode);
		}
	}
	for item in body["input"].as_array_mut().into_iter().flatten() {
		if item["role"] == "system" {
			item["role"] = json!("developer");
		}
		if item["type"] == "function_call" {
			item["namespace"] = json!(TOOLS);
		}
	}
	Ok(body)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ai::openai_responses::types::input::InputItem;

	fn account(scopes: &str) -> Account {
		Account {
			client_id: "oaiapp_1".into(),
			issuer: ISSUER.into(),
			subject: "s".into(),
			email: "someone@example.com".into(),
			scopes: scopes.split_whitespace().map(str::to_string).collect(),
			id_token: Some("IDT".into()),
			tokens: Some(Tokens { access_token: "AT".into(), refresh_token: "RT".into(), expires_at: 0 }),
			expired: false,
		}
	}

	#[test]
	fn requests_keep_to_what_the_plan_route_accepts() {
		let tools: Vec<_> = ["a", "b"].map(|n| Tool::function(n, json!({}), None, Some(true))).into();
		let allowed = crate::ai::tools::apply_allowed_tools(&tools, &["b".into()]).unwrap().0;
		let request = CreateResponseRequest {
			model: "gpt-6.2-sol".into(),
			input: vec![
				InputItem::message("system", "role"),
				InputItem::FunctionCall { call_id: "c".into(), name: "b".into(), arguments: "{}".into() },
			],
			max_output_tokens: Some(9),
			temperature: Some(0.2),
			store: Some(true),
			stream: Some(false),
			parallel_tool_calls: Some(false),
			tools: Some(tools),
			tool_choice: Some(allowed),
			..Default::default()
		};
		let sent = body(&request).unwrap();
		assert_eq!((&sent["store"], &sent["stream"], &sent["tool_choice"]), (&json!(false), &json!(true), &json!("auto")));
		assert!(sent.get("max_output_tokens").is_none() && sent.get("temperature").is_none());
		assert_eq!(sent["input"][0]["role"], "developer");
		assert_eq!(sent["input"][1]["namespace"], TOOLS);
		assert_eq!(sent["tools"].as_array().unwrap().len(), 1);
		assert_eq!((&sent["tools"][0]["type"], &sent["tools"][0]["tools"][0]["name"]), (&json!("namespace"), &json!("b")));
		assert_eq!(sent["tools"][0]["tools"].as_array().unwrap().len(), 1);

		let none = CreateResponseRequest { tool_choice: Some(ToolChoice::Mode(ToolChoiceMode::None)), ..request.clone() };
		let sent = body(&none).unwrap();
		assert!(["tools", "tool_choice", "parallel_tool_calls"].iter().all(|k| sent.get(k).is_none()));

		let hosted = CreateResponseRequest { tools: Some(vec![Tool::CodeInterpreter { container: None }]), tool_choice: None, ..request };
		assert!(body(&hosted).is_err());
	}

	#[test]
	fn first_sign_in_registers_and_later_ones_reuse_the_registration() {
		let query = |known| {
			let url = Attempt::new(5, known).url("urn:uuid:x").unwrap();
			serde_urlencoded::from_str::<std::collections::HashMap<String, String>>(url.split_once('?').unwrap().1).unwrap()
		};
		let first = query(None);
		assert_eq!((first["client_id"].as_str(), first["agent_name_hint"].as_str()), (NEW_CLIENT, APP_NAME));
		assert_eq!(first["redirect_uri"], "http://127.0.0.1:5/auth/callback");
		assert!(!first.contains_key("id_token_hint"));
		let again = query(Some(account(SCOPES)));
		assert_eq!((again["client_id"].as_str(), again["id_token_hint"].as_str()), ("oaiapp_1", "IDT"));
		assert!(!again.contains_key("agent_name_hint") && !again.contains_key("prompt"));
		assert_eq!(query(Some(account("openid")))["prompt"], "consent");
	}

	#[test]
	fn only_our_callback_is_read() {
		let got = callback_query("GET /auth/callback?code=a%2Bb&state=s HTTP/1.1\r\n\r\n").unwrap();
		assert_eq!(got, [("code".into(), "a+b".into()), ("state".into(), "s".into())]);
		assert!(callback_query("GET /favicon.ico HTTP/1.1\r\n\r\n").is_none());
		assert!(callback_query("POST /auth/callback?code=a HTTP/1.1\r\n\r\n").is_none());
	}

	#[test]
	fn status_hides_the_name_and_tells_the_states_apart() {
		let of = |account| status_of(&Store { account, ..Default::default() }, false, None);
		let ready = of(Some(account(SCOPES)));
		assert_eq!((ready.state, ready.account.as_deref()), ("ready", Some("so…@example.com")));
		assert_eq!(of(Some(account("openid"))).state, "no_plan");
		assert_eq!(of(Some(Account { tokens: None, expired: true, ..account(SCOPES) })).state, "expired");
		assert_eq!(of(Some(Account { tokens: None, ..account(SCOPES) })).state, "signed_out");
		assert_eq!(of(None).state, "signed_out");
	}

	#[test]
	fn host_id_is_a_random_uuid() {
		let id = new_host_id();
		assert!(id.starts_with("urn:uuid:") && id.len() == 45 && id.as_bytes()[23] == b'4');
		assert_ne!(id, new_host_id());
	}

	#[test]
	fn models_meant_for_display_keep_their_order() {
		let list = json!({"models": [
			{"slug": "b", "display_name": "B", "visibility": "list"}, {"slug": "x", "visibility": "hide"}, {"slug": "a", "visibility": "list"}
		]});
		assert_eq!(listed(&list), [Model { id: "b".into(), name: "B".into() }, Model { id: "a".into(), name: "a".into() }]);
	}

	#[test]
	fn a_proof_with_a_wrong_signature_is_refused() {
		let part = |v: Value| B64.encode(v.to_string());
		let token = format!("{}.{}.{}", part(json!({"alg": "RS256", "kid": "k"})), part(json!({"iss": ISSUER})), B64.encode([1u8; 256]));
		let keys = Keys { keys: vec![Key { kid: "k".into(), n: B64.encode([0xffu8; 256]), e: "AQAB".into() }] };
		assert!(verify(&token, &keys, "c", "n", 0).unwrap_err().to_string().contains("署名"));
		let none = format!("{}.{}.", part(json!({"alg": "none", "kid": "k"})), part(json!({"iss": ISSUER})));
		assert!(verify(&none, &keys, "c", "n", 0).is_err());
	}
}
