//! つなぐ相手とプロファイルの設定。本体の Control API とのやり取りと、編集中の下書き。
//!
//! 認可の確認は Twitch への問い合わせを含み遅いので、状態の確認とは別の係が受け持つ。
//! 保存済みの内容と下書きは分けて持ち、保存は本体が返した内容で確定する。

use crate::backend::AppEvent;
use crate::history::{PastCmd, PastEvent};
use crate::prep::{PrepCmd, PrepEvent};
use crate::recap::{RecapCmd, RecapEvent};
use crate::stage::{StageCmd, StageEvent};
use crate::mic::{MicCmd, MicEvent};
use crate::words::{WordCmd, WordEvent};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

/// Twitch の2つの役割。`Control API` のパスと同じ順。
pub const ACCOUNTS: [&str; 2] = ["broadcaster", "moderator"];

#[derive(Debug)]
pub enum SetupCmd {
	/// 保存済みの内容を全部読む。
	Load,
	SaveTwitch { broadcaster: String, moderator: String, revision: String, source: String },
	/// 認可を始め、ブラウザーを開く。
	Authorize(usize),
	Rewards,
	SaveAi(Value),
	/// 自分のサーバーが持っているモデルを尋ねる。鍵を含むので、`Debug` には出さない。
	OwnModels(OwnAsk),
	ChatGpt(PlanAct),
	/// 次に開くプロファイルを変える。
	Activate(String),
	/// 以前の設定を、新しいプロファイルとして写す。
	Import(std::path::PathBuf),
	/// AI の役割を書いたファイルが変わるのを待つ。
	WatchRole(std::path::PathBuf),
	Words(WordCmd),
	Mic(MicCmd),
	Past(PastCmd),
	Stage(StageCmd),
	Prep(PrepCmd),
	Recap(RecapCmd),
	/// 登録したアプリの番号と呼び名。
	App(String, String, AppMove),
	/// 報酬を作り変える許可まで付けて、配信者としてログインし直す。
	AuthorizeRewards,
}

#[derive(Debug)]
pub enum SetupEvent {
	Twitch(TwitchSetup),
	/// 済んだか。決めた名前と違うアカウントなら、その名前も。
	Authorized(usize, bool, Option<String>),
	Session(usize, Option<AuthSession>),
	Rewards(Result<Vec<Reward>, String>),
	Ai(Box<AiSetup>),
	Profiles(Vec<Profile>),
	Imported(Result<Imported, String>),
	/// 尋ねたアドレスと、その答え。
	OwnModels(String, Result<OwnAnswer, String>),
	Plan(Plan),
	PlanModels(Vec<(String, String)>),
	/// ログアウトした。ChatGPT の側でも無効にできたか。
	PlanLeft(bool),
	Role(String),
	/// 本体を入れ直すまで使われないなら true。
	Saved(bool),
	Failed(String),
	Words(WordEvent),
	Mic(MicEvent),
	Past(PastEvent),
	Stage(StageEvent),
	Prep(PrepEvent),
	Recap(RecapEvent),
	/// 呼び名と、頼んだこと。できなければ理由。
	App(String, AppMove, Result<(), String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMove {
	Open,
	Close,
	Reopen,
}

/// ChatGPT のログインへの頼み事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAct {
	Check,
	/// ブラウザーでログインする。true なら、別のアカウントで。
	Login(bool),
	Logout,
	/// 使用量の画面をブラウザーで開く。
	Usage,
}

/// ChatGPT のログインの、いまの姿。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
	pub state: PlanState,
	/// 途中を伏せたアカウント名。
	pub account: Option<String>,
	/// 直前のログインがうまくいかなかった訳の名前。
	pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanState {
	/// まだ確かめていない。
	#[default]
	Unknown,
	SignedOut,
	Waiting,
	Ready,
	/// ログインはできたが、プランを使う許可がない。
	NoPlan,
	Expired,
}

fn parse_plan(value: &Value) -> Plan {
	let text = |key: &str| value[key].as_str().map(str::to_string);
	let state = match value["state"].as_str() {
		Some("signed_out") => PlanState::SignedOut,
		Some("waiting") => PlanState::Waiting,
		Some("ready") => PlanState::Ready,
		Some("no_plan") => PlanState::NoPlan,
		Some("expired") => PlanState::Expired,
		_ => PlanState::Unknown,
	};
	Plan { state, account: text("account"), error: text("error") }
}

/// 自分のサーバーへ、モデルの一覧を尋ねる内容。
#[derive(Clone, PartialEq, Eq)]
pub struct OwnAsk {
	pub address: String,
	key: KeyChoice,
}

impl std::fmt::Debug for OwnAsk {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("OwnAsk").field("key", &self.key).finish_non_exhaustive()
	}
}

impl OwnAsk {
	fn body(&self) -> Value {
		let mut body = json!({"server_url": self.address});
		match &self.key {
			// 本体が、同じアドレスの時だけ保存済みの鍵を使う。
			KeyChoice::Keep => {}
			KeyChoice::Environment => body["use_env"] = json!(true),
			KeyChoice::Pasted(key) => body["api_key"] = json!(key),
			KeyChoice::NoKey | KeyChoice::ChatGpt => body["api_key"] = json!(""),
		}
		body
	}
}

/// 自分のサーバーの答え。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnAnswer {
	/// 形をそろえたアドレス。
	pub address: String,
	pub models: Vec<String>,
}

/// 自分のサーバーのモデルの一覧。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OwnModels {
	#[default]
	Unasked,
	Asking,
	Ready(Vec<String>),
	/// 本体が返した訳の名前。
	Failed(String),
}

/// 保存の確認に答える時間まで待つ。
const APP_PATIENCE: Duration = Duration::from_secs(60);
/// 券の更新と、モデルの一覧の両方を待つ。
const PLAN_PATIENCE: Duration = Duration::from_secs(35);
/// 無効にする頼みは、本体が何度かやり直す。
const LEAVE_PATIENCE: Duration = Duration::from_secs(60);
/// 本体が相手を待つ時間より、少し長く待つ。
const OWN_PATIENCE: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TwitchSetup {
	pub broadcaster: String,
	pub moderator: String,
	pub revision: String,
	pub source: String,
	pub restart_required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthSession {
	pub pending: bool,
	pub code: String,
	pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reward {
	pub id: String,
	pub title: String,
	pub cost: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
	pub id: String,
	pub label: String,
	pub active: bool,
}

/// 取り込みの結果。写せなかった物も持つ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
	pub id: String,
	pub label: String,
	pub left_out: Vec<String>,
	pub keys_left: bool,
	/// 0.x の設定の時だけ。(配線に直せた数, 手直しが要る数)
	pub converted: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Importing {
	#[default]
	No,
	Busy,
	Done(Imported),
	Failed(String),
}

/// 本体に保存されている AI の設定。画面で扱わない項目も、保存で失わないよう元のまま持つ。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiSetup {
	pub raw: Value,
}

impl AiSetup {
	fn text(&self, key: &str) -> &str {
		self.raw.get(key).and_then(Value::as_str).unwrap_or_default()
	}

	fn flag(&self, key: &str) -> bool {
		self.raw.get(key).and_then(Value::as_bool).unwrap_or(false)
	}

	pub fn configured(&self) -> bool {
		self.flag("configured") && self.flag("enabled")
	}

	pub fn has_key(&self) -> bool {
		!matches!(self.text("credential_source"), "" | "missing")
	}

	/// ChatGPT のプランを使う設定か。
	pub fn on_plan(&self) -> bool {
		self.text("api_key_source") == "chatgpt"
	}

	/// 鍵を使わない設定か。
	pub fn keyless(&self) -> bool {
		self.text("credential_source") == "none"
	}

	/// 自分のサーバーを使う設定なら、そのアドレス。
	pub fn server(&self) -> Option<&str> {
		Some(self.text("server_url")).filter(|url| !url.is_empty())
	}

	/// 鍵を環境変数から読む設定なら、その名前。
	pub fn key_env(&self) -> Option<&str> {
		(self.text("credential_source") == "environment").then(|| self.text("api_key_env")).filter(|env| !env.is_empty())
	}

	pub fn display_name(&self) -> &str {
		self.text("display_name")
	}

	pub fn name(&self) -> &str {
		match self.display_name() {
			"" => self.text("persona_id"),
			name => name,
		}
	}

	pub fn avatar_base_key(&self) -> &str {
		match self.text("avatar_base_key") {
			"" => DEFAULT_BASE_KEY,
			key => key,
		}
	}
}

pub const DEFAULT_BASE_KEY: &str = "un-motion/frame/ai-avatar";

pub struct Service {
	pub name: &'static str,
	pub env: &'static str,
	pub models: &'static [&'static str],
}

/// 本体が対応する AI サービス。モデル名の頭で本体側の判定と一致する。
pub const SERVICES: &[Service] = &[
	Service { name: "OpenAI", env: "VAC_OPENAI_API_KEY", models: &["gpt-6-luna", "gpt-6.1-terra", "gpt-6.2-sol", "gpt-6.3-astra"] },
	Service { name: "Gemini", env: "VAC_GEMINI_API_KEY", models: &["gemini-4-hydrogen", "gemini-4-neon", "gemini-4-carbon"] },
	Service {
		name: "Claude",
		env: "VAC_ANTHROPIC_API_KEY",
		models: &["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5", "claude-fable-5-2"],
	},
	Service { name: "Grok", env: "VAC_XAI_API_KEY", models: &["grok-4.7", "grok-4.3"] },
	// 名前は画面の言語に合わせて出す。モデルはサーバーに尋ねる。
	Service { name: "", env: "VAC_OWN_SERVER_API_KEY", models: &[] },
];
/// 自分のサーバーの番号。
pub const OWN: usize = 4;

pub fn service_of(model: &str) -> usize {
	let prefix = ["gemini-", "claude-", "grok-"].iter().position(|p| model.starts_with(p));
	prefix.map_or(0, |i| i + 1)
}

/// AI が反応する出来事。本体の channel 名。
pub const TRIGGERS: [&str; 4] = ["user", "twitch.chat", "twitch.channel_point", "runtime.event"];
pub const POLICIES: [&str; 3] = ["watch", "conversation", "active"];

#[derive(Clone, PartialEq, Eq)]
pub enum KeyChoice {
	/// 保存済みのまま。
	Keep,
	Environment,
	/// 貼り付けた鍵。画面にもログにも出さない。
	Pasted(String),
	/// 自分のサーバーで、鍵を使わない。
	NoKey,
	/// 鍵の代わりに、ChatGPT のプランを使う。
	ChatGpt,
}

impl std::fmt::Debug for KeyChoice {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			Self::Keep => "Keep",
			Self::Environment => "Environment",
			Self::Pasted(_) => "Pasted(hidden)",
			Self::NoKey => "NoKey",
			Self::ChatGpt => "ChatGpt",
		})
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiDraft {
	pub name: String,
	pub model: String,
	/// 自分のサーバーのアドレス。ほかの AI サービスなら `None`。
	pub server: Option<String>,
	pub key: KeyChoice,
	pub triggers: [bool; 4],
	extra_triggers: Vec<String>,
	pub policy: usize,
	pub role: String,
	pub avatar: bool,
}

impl AiDraft {
	pub fn from_saved(saved: &AiSetup, default_name: &str, default_role: &str) -> Self {
		let or = |value: &str, default: &str| if value.is_empty() { default.to_string() } else { value.to_string() };
		let all: Vec<String> = saved
			.raw
			.get("observe_triggers")
			.and_then(Value::as_array)
			.into_iter()
			.flatten()
			.filter_map(|v| v.as_str().map(str::to_string))
			.collect();
		let mut triggers = TRIGGERS.map(|t| all.iter().any(|x| x == t));
		if all.is_empty() {
			triggers[0] = true;
		}
		let policy = POLICIES.iter().position(|p| *p == saved.text("response_policy"));
		Self {
			name: or(saved.name(), default_name),
			model: or(saved.text("model"), SERVICES[0].models[0]),
			server: saved.server().map(str::to_string),
			key: if saved.on_plan() { KeyChoice::ChatGpt } else if saved.has_key() { KeyChoice::Keep } else { KeyChoice::Environment },
			triggers,
			extra_triggers: all.into_iter().filter(|t| !TRIGGERS.contains(&t.as_str())).collect(),
			policy: policy.unwrap_or(1),
			role: or(saved.text("custom_instructions"), default_role),
			avatar: saved.flag("avatar_actions") && saved.flag("avatar_publish"),
		}
	}

	pub fn service(&self) -> usize {
		if self.server.is_some() { OWN } else { service_of(&self.model) }
	}

	/// 鍵はサービスごとに違う。前のサービスの鍵を使い回さない。保存済みの相手へ戻った時は、その設定へ戻す。
	pub fn set_service(&mut self, i: usize, saved: &AiSetup) {
		if self.service() == i {
			return;
		}
		if i == OWN {
			let back = saved.server();
			self.server = Some(back.unwrap_or_default().to_string());
			self.model = back.map_or_else(String::new, |_| saved.text("model").to_string());
			self.key = if back.is_some() { KeyChoice::Keep } else { KeyChoice::NoKey };
		} else {
			self.server = None;
			self.model = SERVICES[i].models[0].to_string();
			self.key = if i == 0 && saved.on_plan() { KeyChoice::ChatGpt } else { KeyChoice::Environment };
		}
	}

	/// 別のアドレスは別の相手。保存済みの鍵も、前の相手のモデルも持ち越さない。
	pub fn set_server(&mut self, address: &str) -> bool {
		let address = address.trim();
		if self.server.as_deref().is_none_or(|old| old == address) {
			return false;
		}
		self.server = Some(address.to_string());
		self.model.clear();
		if self.key == KeyChoice::Keep {
			self.key = KeyChoice::NoKey;
		}
		true
	}

	pub fn ask(&self) -> Option<OwnAsk> {
		let address = self.server.clone().filter(|address| !address.is_empty())?;
		Some(OwnAsk { address, key: self.key.clone() })
	}

	/// 保存できない理由があれば、その段。
	pub fn problem(&self) -> Option<AiProblem> {
		if self.name.trim().is_empty() {
			Some(AiProblem::Name)
		} else if self.server.as_deref() == Some("") {
			Some(AiProblem::Server)
		} else if self.model.is_empty() {
			Some(AiProblem::Model)
		} else if !self.triggers.contains(&true) && self.extra_triggers.is_empty() {
			Some(AiProblem::Triggers)
		} else {
			None
		}
	}

	pub fn body(&self, saved: &AiSetup) -> Value {
		let triggers: Vec<&str> = TRIGGERS
			.iter()
			.zip(self.triggers)
			.filter_map(|(name, on)| on.then_some(*name))
			.chain(self.extra_triggers.iter().map(String::as_str))
			.collect();
		let mut body = json!({
			"expected_revision": saved.text("revision"),
			"persona_id": match saved.text("persona_id") { "" => "companion", id => id },
			"display_name": self.name.trim(),
			"model": self.model,
			"confirm_inline": false,
			"custom_instructions": self.role.trim(),
			"observe_triggers": triggers,
			"response_policy": POLICIES[self.policy],
		});
		if let Some(server) = &self.server {
			body["server_url"] = json!(server);
		}
		match &self.key {
			KeyChoice::Keep => {
				// 平文保存の設定は、本体が毎回の確認を求める。すでに選ばれている方法を変えない。
				if let Some(source) = saved.raw.get("api_key_source").filter(|v| !v.is_null()) {
					body["api_key_source"] = source.clone();
					body["confirm_inline"] = json!(source == "inline");
				}
				if let Some(env) = saved.raw.get("api_key_env").filter(|v| !v.is_null()) {
					body["api_key_env"] = env.clone();
				}
			}
			KeyChoice::Environment => {
				body["api_key_source"] = json!("environment");
				body["api_key_env"] = json!(SERVICES[self.service()].env);
			}
			KeyChoice::NoKey => body["api_key_source"] = json!("none"),
			KeyChoice::ChatGpt => body["api_key_source"] = json!("chatgpt"),
			KeyChoice::Pasted(key) => {
				body["api_key_source"] = json!("file");
				body["api_key"] = json!(key);
			}
		}
		// 画面の切り替えは「実際に送る」まで。触っていなければ保存済みの組み合わせを保つ。
		let was = saved.flag("avatar_actions") && saved.flag("avatar_publish");
		let (actions, publish) =
			if self.avatar == was { (saved.flag("avatar_actions"), saved.flag("avatar_publish")) } else { (self.avatar, self.avatar) };
		body["avatar_actions"] = json!(actions);
		body["avatar_publish"] = json!(publish);
		if actions {
			body["avatar_link_id"] = json!(match saved.text("avatar_link_id") {
				"" => "ai_avatar",
				id => id,
			});
			body["avatar_base_key"] = json!(saved.avatar_base_key());
		}
		body
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiProblem {
	Name,
	Server,
	Model,
	Triggers,
}

/// ログイン名の決まり。表示名や URL を弾く。
pub fn valid_login(login: &str) -> bool {
	(1..=25).contains(&login.len()) && login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 画面が持つ、設定のいまの姿。
#[derive(Default)]
pub struct Links {
	pub twitch: Option<TwitchSetup>,
	pub logins: [String; 2],
	pub authorized: [Option<bool>; 2],
	/// 決めた名前と違うアカウントでログインしている時、その名前。
	pub others: [Option<String>; 2],
	pub sessions: [Option<AuthSession>; 2],
	pub rewards: Option<Result<Vec<Reward>, String>>,
	pub ai: Option<AiSetup>,
	pub ai_draft: Option<AiDraft>,
	pub own_models: OwnModels,
	pub plan: Plan,
	/// ChatGPT のプランで使えるモデル。(番号, 呼び名)
	pub plan_models: Vec<(String, String)>,
	pub profiles: Vec<Profile>,
	pub importing: Importing,
	/// 保存したが、本体を入れ直すまで使われない。
	pub waiting_restart: bool,
	pub saving: bool,
	pub error: Option<String>,
}

impl Links {
	/// `logins` は入力中の値。欄を離れる前でも変更に気づけるようにする。
	pub fn twitch_dirty(&self, logins: [&str; 2]) -> bool {
		self.twitch.as_ref().is_some_and(|t| t.broadcaster != logins[0] || t.moderator != logins[1])
	}

	/// 名前かログインが足りないと分かっている。まだ確かめ終えていない間は言わない。
	pub fn twitch_missing(&self) -> bool {
		self.twitch.as_ref().is_some_and(|t| t.broadcaster.is_empty() || self.authorized.contains(&Some(false)))
	}

	pub fn twitch_ready(&self) -> bool {
		self.authorized == [Some(true); 2]
	}

	pub fn apply(&mut self, event: SetupEvent, default_name: &str, default_role: &str) {
		match event {
			SetupEvent::Twitch(setup) => {
				let logins = [setup.broadcaster.clone(), setup.moderator.clone()];
				// 入力中の下書きは、読み直しで消さない。
				if self.twitch.is_none() || !self.twitch_dirty([&self.logins[0], &self.logins[1]]) || self.saving {
					self.logins = logins;
				}
				if let Some(old) = &self.twitch {
					// 名前が変わったら、前のアカウントのログインを当てにしない。
					for (i, changed) in [old.broadcaster != setup.broadcaster, old.moderator != setup.moderator].into_iter().enumerate() {
						if changed {
							(self.authorized[i], self.others[i], self.sessions[i]) = (None, None, None);
						}
					}
				}
				self.twitch = Some(setup);
			}
			SetupEvent::Authorized(i, ok, other) => {
				self.authorized[i] = Some(ok);
				let settled = ok || other.is_some();
				self.others[i] = other;
				if settled {
					self.sessions[i] = None;
				}
			}
			SetupEvent::Session(i, session) => self.sessions[i] = session,
			SetupEvent::Rewards(rewards) => self.rewards = Some(rewards),
			SetupEvent::Ai(saved) => {
				let clean = self.saving || !self.ai_dirty(default_name, default_role);
				if clean {
					self.ai_draft = Some(AiDraft::from_saved(&saved, default_name, default_role));
				}
				self.ai = Some(*saved);
			}
			SetupEvent::OwnModels(asked, result) => {
				// 待つ間にアドレスを書き換えたなら、古い相手の答えは使わない。
				let Some(draft) = self.ai_draft.as_mut().filter(|d| d.server.as_ref() == Some(&asked)) else { return };
				self.own_models = match result {
					Ok(answer) => {
						draft.server = Some(answer.address);
						if let [only] = answer.models.as_slice()
							&& draft.model.is_empty()
						{
							draft.model = only.clone();
						}
						OwnModels::Ready(answer.models)
					}
					Err(reason) => OwnModels::Failed(reason),
				};
			}
			SetupEvent::Plan(plan) => {
				if plan.state != PlanState::Ready || plan.account != self.plan.account {
					self.plan_models.clear();
				}
				self.plan = plan;
			}
			SetupEvent::PlanModels(models) => self.plan_models = models,
			SetupEvent::PlanLeft(_) => {}
			SetupEvent::Profiles(profiles) => self.profiles = profiles,
			SetupEvent::Imported(result) => {
				self.importing = match result {
					Ok(imported) => Importing::Done(imported),
					Err(reason) => Importing::Failed(reason),
				};
			}
			SetupEvent::Words(_) | SetupEvent::Mic(_) | SetupEvent::Past(_) | SetupEvent::Stage(_) | SetupEvent::Prep(_) | SetupEvent::Recap(_) | SetupEvent::App(..) => {}
			SetupEvent::Role(role) => {
				if let Some(draft) = &mut self.ai_draft {
					draft.role = role;
				}
			}
			SetupEvent::Saved(restart) => {
				self.saving = false;
				self.error = None;
				self.waiting_restart |= restart;
			}
			SetupEvent::Failed(reason) => {
				self.saving = false;
				self.error = Some(reason);
			}
		}
	}

	/// いま選べるモデル。(番号, 呼び名)
	pub fn models(&self) -> Vec<(&str, &str)> {
		let Some(draft) = &self.ai_draft else { return Vec::new() };
		match &self.own_models {
			OwnModels::Ready(models) if draft.server.is_some() => models.iter().map(|m| (m.as_str(), m.as_str())).collect(),
			_ if draft.key == KeyChoice::ChatGpt && !self.plan_models.is_empty() => {
				self.plan_models.iter().map(|(id, name)| (id.as_str(), name.as_str())).collect()
			}
			_ => SERVICES[draft.service()].models.iter().map(|m| (*m, *m)).collect(),
		}
	}

	pub fn ai_dirty(&self, default_name: &str, default_role: &str) -> bool {
		match (&self.ai, &self.ai_draft) {
			(Some(saved), Some(draft)) => *draft != AiDraft::from_saved(saved, default_name, default_role),
			_ => false,
		}
	}
}

#[derive(Clone)]
pub struct Api {
	client: reqwest::blocking::Client,
	port: std::sync::Arc<std::sync::atomic::AtomicU16>,
}

impl Api {
	pub fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
		self.send(method, path, body, None, None)
	}

	/// ほかのサービスの返事を待つ、時間のかかる頼み事。
	pub fn patient(&self, method: reqwest::Method, path: &str, body: Option<&Value>, wait: Duration) -> Result<Value, String> {
		self.send(method, path, body, None, Some(wait))
	}

	/// 読んだ時の内容から変わっていない時だけ書く。
	pub fn call_if(&self, method: reqwest::Method, path: &str, body: &Value, hash: &str) -> Result<Value, String> {
		self.send(method, path, Some(body), Some(hash), None)
	}

	fn send(&self, method: reqwest::Method, path: &str, body: Option<&Value>, hash: Option<&str>, wait: Option<Duration>) -> Result<Value, String> {
		let port = self.port.load(std::sync::atomic::Ordering::Relaxed);
		let mut request = self.client.request(method, format!("http://127.0.0.1:{port}/api/v1/control/{path}"));
		if let Some(body) = body {
			request = request.json(body);
		}
		if let Some(wait) = wait {
			request = request.timeout(wait);
		}
		if let Some(hash) = hash {
			request = request.header("If-Match", format!("b3:{hash}"));
		}
		let response = request.send().map_err(|_| String::new())?;
		let ok = response.status().is_success();
		let value = response.json::<Value>().unwrap_or(Value::Null);
		if ok {
			return Ok(value);
		}
		let reason = ["reason", "detail", "message", "error"].iter().find_map(|key| value.get(*key).and_then(Value::as_str));
		Err(reason.unwrap_or_default().to_string())
	}

	fn get(&self, path: &str) -> Result<Value, String> {
		self.call(reqwest::Method::GET, path, None)
	}
}

/// 聞き取りの部品まで写す時に待つ上限。
const IMPORT_PATIENCE: Duration = Duration::from_secs(300);

pub fn spawn(proxy: EventLoopProxy<AppEvent>, port: std::sync::Arc<std::sync::atomic::AtomicU16>) -> Sender<SetupCmd> {
	let (tx, rx) = channel();
	std::thread::spawn(move || serve(&proxy, &rx, port));
	tx
}

/// 足したばかりの配線は、本体が読むまで見えない。その間も待つ回数。
const MIC_WATCH: u32 = 60;

fn serve(proxy: &EventLoopProxy<AppEvent>, rx: &Receiver<SetupCmd>, port: std::sync::Arc<std::sync::atomic::AtomicU16>) {
	let Ok(client) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12)).build() else { return };
	let api = Api { client, port };
	let send = |event: SetupEvent| proxy.send_event(AppEvent::Setup(event)).is_ok();
	let mut pending = [false; 2];
	let mut plan_pending = false;
	// マイクの用意が終わるまで、進みを見続ける残り回数。
	let mic_watch = std::cell::Cell::new(0u32);
	let mic = |cmd: MicCmd| {
		crate::mic::run(&api, cmd, &|event| {
			if let MicEvent::Setup(setup) = &event {
				mic_watch.set(match setup {
					Some(setup) if setup.settled() => 0,
					Some(_) => MIC_WATCH,
					None => mic_watch.get(),
				});
			}
			send(SetupEvent::Mic(event));
		});
	};
	let mut role: Option<(std::path::PathBuf, Option<std::time::SystemTime>)> = None;
	loop {
		let wait = if pending.contains(&true) || plan_pending { 2 } else { 1 };
		let cmd = match rx.recv_timeout(Duration::from_secs(wait)) {
			Ok(cmd) => Some(cmd),
			Err(RecvTimeoutError::Timeout) => None,
			Err(RecvTimeoutError::Disconnected) => return,
		};
		match cmd {
			None => {
				for i in 0..2 {
					if !pending[i] {
						continue;
					}
					let session = api.get(&format!("oauth/twitch/{}/status", ACCOUNTS[i])).ok().map(|v| parse_session(&v));
					pending[i] = session.as_ref().is_some_and(|(session, _)| session.pending);
					if let Some((session, authorized)) = session {
						send(SetupEvent::Session(i, Some(session)));
						if authorized {
							send(authorization(&api, i));
						}
					}
				}
				if plan_pending && let Ok(value) = api.get("desktop/ai/chatgpt") {
					let plan = parse_plan(&value);
					plan_pending = plan.state == PlanState::Waiting;
					send(SetupEvent::Plan(plan.clone()));
					settle_plan(&api, proxy, &plan);
				}
				if mic_watch.get() > 0 {
					mic_watch.set(mic_watch.get() - 1);
					mic(MicCmd::Load);
				}
				if let Some((path, seen)) = &mut role {
					let now = std::fs::metadata(&*path).and_then(|m| m.modified()).ok();
					if now != *seen {
						*seen = now;
						if let Ok(text) = std::fs::read_to_string(&*path)
							&& !text.trim().is_empty()
						{
							send(SetupEvent::Role(text.trim_start_matches('\u{feff}').replace("\r\n", "\n").trim().to_string()));
						}
					}
				}
			}
			Some(SetupCmd::Load) => {
				load(&api, &send);
				plan_pending = check_plan(&api, proxy);
				mic(MicCmd::Load);
				crate::words::run(&api, WordCmd::Load, &|event| {
					send(SetupEvent::Words(event));
				});
			}
			Some(SetupCmd::Words(cmd)) => crate::words::run(&api, cmd, &|event| {
				send(SetupEvent::Words(event));
			}),
			Some(SetupCmd::Past(cmd)) => crate::history::run(&api, cmd, &|event| {
				send(SetupEvent::Past(event));
			}),
			Some(SetupCmd::Stage(cmd)) => crate::stage::run(&api, cmd, &|event| {
				send(SetupEvent::Stage(event));
			}),
			// Twitch や OBS を待つので、ほかの操作を止めないよう別に走らせる。
			Some(SetupCmd::Prep(cmd)) => {
				let (api, proxy) = (api.clone(), proxy.clone());
				std::thread::spawn(move || {
					crate::prep::run(&api, cmd, &|event| {
						let _ = proxy.send_event(AppEvent::Setup(SetupEvent::Prep(event)));
					});
				});
			}
			Some(SetupCmd::App(id, name, step)) => {
				let (api, proxy) = (api.clone(), proxy.clone());
				std::thread::spawn(move || {
					let path = format!("managed_apps/{}/", crate::backend::path_segment(&id));
					let result = match step {
						AppMove::Open => api.patient(reqwest::Method::POST, &(path + "start"), None, APP_PATIENCE),
						_ => api.patient(reqwest::Method::POST, &(path + "close"), Some(&json!({"reopen": step == AppMove::Reopen})), APP_PATIENCE),
					};
					let _ = proxy.send_event(AppEvent::Setup(SetupEvent::App(name, step, result.map(drop))));
				});
			}
			Some(SetupCmd::Recap(cmd)) => {
				let (api, proxy) = (api.clone(), proxy.clone());
				std::thread::spawn(move || {
					crate::recap::run(&api, cmd, &|event| {
						let _ = proxy.send_event(AppEvent::Setup(SetupEvent::Recap(event)));
					});
				});
			}
			Some(SetupCmd::Mic(cmd)) => {
				mic_watch.set(MIC_WATCH);
				mic(cmd);
			}
			Some(SetupCmd::SaveTwitch { broadcaster, moderator, revision, source }) => {
				let body = json!({"broadcaster": broadcaster, "moderator": moderator, "revision": revision, "expected_source": source});
				match api.call(reqwest::Method::PUT, "twitch/setup", Some(&body)) {
					Ok(value) => {
						let setup = parse_twitch(&value);
						let restart = setup.restart_required;
						send(SetupEvent::Twitch(setup));
						send(SetupEvent::Saved(restart));
						for i in 0..ACCOUNTS.len() {
							send(authorization(&api, i));
						}
					}
					Err(reason) => drop(send(SetupEvent::Failed(reason))),
				}
			}
			Some(cmd @ (SetupCmd::Authorize(_) | SetupCmd::AuthorizeRewards)) => {
				let (i, query) = match cmd {
					SetupCmd::Authorize(i) => (i, ""),
					_ => (0, "?rewards=true"),
				};
				let account = ACCOUNTS[i];
				match api.call(reqwest::Method::POST, &format!("oauth/twitch/{account}/start{query}"), None) {
					Ok(value) if value.get("outcome").and_then(Value::as_str) == Some("already_authorized") => {
						send(SetupEvent::Authorized(i, true, None));
					}
					Ok(value) => {
						pending[i] = true;
						if let Some(session) = value.get("session").filter(|s| !s.is_null()) {
							send(SetupEvent::Session(i, Some(parse_session(session).0)));
						}
						if let Err(reason) = api.call(reqwest::Method::POST, &format!("oauth/twitch/{account}/open"), None) {
							send(SetupEvent::Failed(reason));
						}
					}
					Err(reason) => drop(send(SetupEvent::Failed(reason))),
				}
			}
			Some(SetupCmd::Rewards) => {
				send(SetupEvent::Rewards(api.get("oauth/twitch/broadcaster/rewards").and_then(|v| parse_rewards(&v))));
			}
			Some(SetupCmd::SaveAi(body)) => match api.call(reqwest::Method::PUT, "desktop/active-profile/ai", Some(&body)) {
				Ok(mut value) => {
					send(SetupEvent::Ai(Box::new(AiSetup { raw: value["status"].take() })));
					send(SetupEvent::Saved(true));
				}
				Err(reason) => drop(send(SetupEvent::Failed(reason))),
			},
			// 相手の返事を待つので、ほかの操作を止めないよう別に走らせる。
			Some(SetupCmd::OwnModels(ask)) => {
				let (api, proxy) = (api.clone(), proxy.clone());
				std::thread::spawn(move || {
					let result = api.patient(reqwest::Method::POST, "desktop/ai/own_models", Some(&ask.body()), OWN_PATIENCE).map(|value| OwnAnswer {
						address: string(&value, "server_url"),
						models: value["models"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
					});
					let _ = proxy.send_event(AppEvent::Setup(SetupEvent::OwnModels(ask.address, result)));
				});
			}
			Some(SetupCmd::ChatGpt(PlanAct::Check)) => plan_pending = check_plan(&api, proxy),
			Some(SetupCmd::ChatGpt(PlanAct::Login(another))) => {
				match api.call(reqwest::Method::POST, "desktop/ai/chatgpt/login", Some(&json!({"another": another}))) {
					Ok(value) => {
						plan_pending = true;
						send(SetupEvent::Plan(parse_plan(&value)));
					}
					Err(_) => drop(send(SetupEvent::Failed(String::new()))),
				}
			}
			Some(SetupCmd::ChatGpt(PlanAct::Logout)) => {
				match api.patient(reqwest::Method::POST, "desktop/ai/chatgpt/logout", None, LEAVE_PATIENCE) {
					Ok(value) => {
						send(SetupEvent::PlanLeft(value["confirmed"] == true));
						plan_pending = check_plan(&api, proxy);
						reload_ai(&api, &send);
					}
					Err(_) => drop(send(SetupEvent::Failed(String::new()))),
				}
			}
			Some(SetupCmd::ChatGpt(PlanAct::Usage)) => {
				if api.call(reqwest::Method::POST, "desktop/ai/chatgpt/usage", None).is_err() {
					send(SetupEvent::Failed(String::new()));
				}
			}
			Some(SetupCmd::Activate(id)) => {
				let path = format!("desktop/profiles/{}/activate", crate::backend::path_segment(&id));
				match api.call(reqwest::Method::POST, &path, None) {
					Ok(_) => {
						load_profiles(&api, &send);
						send(SetupEvent::Saved(true));
					}
					Err(reason) => drop(send(SetupEvent::Failed(reason))),
				}
			}
			// 大きなファイルを写すこともあるので、ほかの操作を止めない。
			Some(SetupCmd::Import(path)) => {
				let (api, proxy) = (api.clone(), proxy.clone());
				std::thread::spawn(move || {
					let send = |event: SetupEvent| proxy.send_event(AppEvent::Setup(event)).is_ok();
					let result = api.patient(reqwest::Method::POST, "desktop/profiles/import", Some(&serde_json::json!({ "path": path })), IMPORT_PATIENCE);
					if result.is_ok() {
						load_profiles(&api, &send);
					}
					send(SetupEvent::Imported(result.map(|value| parse_imported(&value))));
				});
			}
			Some(SetupCmd::WatchRole(path)) => {
				let seen = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
				role = Some((path, seen));
			}
		}
	}
}

fn load_profiles(api: &Api, send: &impl Fn(SetupEvent) -> bool) {
	if let Ok(value) = api.get("desktop/profiles") {
		send(SetupEvent::Profiles(parse_profiles(&value)));
	}
}

fn reload_ai(api: &Api, send: &impl Fn(SetupEvent) -> bool) {
	if let Ok(value) = api.get("desktop/active-profile/ai") {
		send(SetupEvent::Ai(Box::new(AiSetup { raw: value })));
	}
}

/// ChatGPT のログインを確かめる。ブラウザーの返事を待っている間なら true。
fn check_plan(api: &Api, proxy: &EventLoopProxy<AppEvent>) -> bool {
	let Ok(value) = api.get("desktop/ai/chatgpt") else { return false };
	let plan = parse_plan(&value);
	let _ = proxy.send_event(AppEvent::Setup(SetupEvent::Plan(plan.clone())));
	settle_plan(api, proxy, &plan);
	plan.state == PlanState::Waiting
}

/// ログインできていれば、鍵の有無を読み直し、使えるモデルを尋ねる。返事を待つので、別に走らせる。
fn settle_plan(api: &Api, proxy: &EventLoopProxy<AppEvent>, plan: &Plan) {
	if plan.state != PlanState::Ready {
		return;
	}
	let (api, proxy) = (api.clone(), proxy.clone());
	std::thread::spawn(move || {
		let send = |event: SetupEvent| proxy.send_event(AppEvent::Setup(event)).is_ok();
		reload_ai(&api, &send);
		if let Ok(value) = api.patient(reqwest::Method::GET, "desktop/ai/chatgpt/models", None, PLAN_PATIENCE) {
			let models = value["models"].as_array().into_iter().flatten();
			send(SetupEvent::PlanModels(models.map(|m| (string(m, "id"), string(m, "name"))).collect()));
		} else {
			// 券が使えなくなっていれば、ここで分かる。
			if let Ok(value) = api.get("desktop/ai/chatgpt") {
				send(SetupEvent::Plan(parse_plan(&value)));
			}
		}
	});
}

fn load(api: &Api, send: &impl Fn(SetupEvent) -> bool) {
	reload_ai(api, send);
	load_profiles(api, send);
	if let Ok(value) = api.get("twitch/setup") {
		send(SetupEvent::Twitch(parse_twitch(&value)));
	}
	for i in 0..ACCOUNTS.len() {
		send(authorization(api, i));
	}
}

/// 確かめられない時は、ログインし直せるよう「済んでいない」とする。
fn authorization(api: &Api, i: usize) -> SetupEvent {
	let value = api.get(&format!("oauth/twitch/{}/authorization", ACCOUNTS[i])).unwrap_or_default();
	let other = value.get("other_account").and_then(Value::as_str).map(str::to_string);
	SetupEvent::Authorized(i, value.get("authorized").and_then(Value::as_bool).unwrap_or(false), other)
}

fn parse_imported(value: &Value) -> Imported {
	let count = |key: &str| value["converted"][key].as_u64();
	Imported {
		id: string(&value["profile"], "id"),
		label: string(&value["profile"], "label"),
		left_out: value["left_out"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
		keys_left: value["keys_left"].as_bool().unwrap_or(false),
		converted: count("done").zip(count("todo")),
	}
}

fn string(value: &Value, key: &str) -> String {
	value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn parse_twitch(value: &Value) -> TwitchSetup {
	TwitchSetup {
		broadcaster: string(value, "broadcaster"),
		moderator: string(value, "moderator"),
		revision: string(value, "revision"),
		source: string(value, "source_path"),
		restart_required: value.get("restart_required").and_then(Value::as_bool).unwrap_or(false),
	}
}

/// (手続きの姿, 認可が済んだか)
fn parse_session(value: &Value) -> (AuthSession, bool) {
	let status = string(value, "status");
	let error = match status.as_str() {
		"failed" => Some(string(value, "last_error")),
		"expired" | "canceled" => Some(String::new()),
		_ => None,
	};
	(AuthSession { pending: status == "pending", code: string(value, "user_code"), error }, status == "authorized")
}

fn parse_rewards(value: &Value) -> Result<Vec<Reward>, String> {
	if value.get("available").and_then(Value::as_bool) == Some(false) {
		return Err(string(value, "reason"));
	}
	Ok(value
		.get("rewards")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.map(|r| Reward { id: string(r, "id"), title: string(r, "title"), cost: r.get("cost").and_then(Value::as_u64).unwrap_or(0) })
		.filter(|r| !r.id.is_empty())
		.collect())
}

fn parse_profiles(value: &Value) -> Vec<Profile> {
	let current = string(value, "current_profile_id");
	value
		.get("profiles")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.map(|p| {
			let id = string(p, "id");
			Profile { active: id == current, label: string(p, "label"), id }
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn saved() -> AiSetup {
		AiSetup {
			raw: json!({
				"configured": true, "enabled": true, "revision": "r1", "persona_id": "cohost", "display_name": "AI共演者",
				"model": "gemini-4-neon", "custom_instructions": "一行目\n二行目", "observe_triggers": ["user", "my.own"],
				"response_policy": "watch", "credential_source": "environment", "api_key_source": "environment",
				"api_key_env": "MY_KEY", "avatar_actions": true, "avatar_publish": false,
				"avatar_link_id": "kal", "avatar_base_key": "a/b",
			}),
		}
	}

	#[test]
	fn saving_without_edits_keeps_everything_the_screen_does_not_show() {
		let saved = saved();
		let draft = AiDraft::from_saved(&saved, "", "");
		let body = draft.body(&saved);
		assert_eq!(body["persona_id"], "cohost");
		assert_eq!(body["custom_instructions"], "一行目\n二行目");
		assert_eq!(body["observe_triggers"], json!(["user", "my.own"]));
		assert_eq!((&body["api_key_source"], &body["api_key_env"]), (&json!("environment"), &json!("MY_KEY")));
		assert_eq!((&body["avatar_actions"], &body["avatar_publish"]), (&json!(true), &json!(false)));
		assert_eq!((&body["avatar_link_id"], &body["avatar_base_key"]), (&json!("kal"), &json!("a/b")));
	}

	#[test]
	fn pasted_key_goes_to_the_profile_file_and_never_to_debug_output() {
		let saved = saved();
		let mut draft = AiDraft::from_saved(&saved, "", "");
		draft.key = KeyChoice::Pasted("sk-secret".into());
		assert_eq!(draft.body(&saved)["api_key_source"], "file");
		assert!(!format!("{draft:?}").contains("sk-secret"));
	}

	#[test]
	fn own_server_never_inherits_a_key_or_a_model() {
		let saved = saved();
		let mut draft = AiDraft::from_saved(&saved, "", "");
		draft.key = KeyChoice::Pasted("sk-secret-of-gemini".into());
		draft.set_service(OWN, &saved);
		assert_eq!((draft.key.clone(), draft.model.as_str(), draft.problem()), (KeyChoice::NoKey, "", Some(AiProblem::Server)));
		assert!(draft.set_server(" http://127.0.0.1:8080 "));
		assert_eq!(draft.problem(), Some(AiProblem::Model));

		let mut links = Links { ai: Some(saved.clone()), ai_draft: Some(draft), ..Default::default() };
		let answer = |models: &[&str]| Ok(OwnAnswer { address: "http://127.0.0.1:8080/v1".into(), models: models.iter().map(|m| m.to_string()).collect() });
		links.apply(SetupEvent::OwnModels("http://old".into(), answer(&["old"])), "", "");
		assert_eq!(links.own_models, OwnModels::Unasked);
		links.apply(SetupEvent::OwnModels("http://127.0.0.1:8080".into(), answer(&["gemma"])), "", "");
		let draft = links.ai_draft.as_mut().unwrap();
		assert_eq!(draft.model, "gemma");
		let body = draft.body(&saved);
		assert_eq!((&body["server_url"], &body["api_key_source"], &body["api_key_env"]), (&json!("http://127.0.0.1:8080/v1"), &json!("none"), &Value::Null));

		// 保存済みの鍵は、アドレスを変えたら手放す。
		let own = AiSetup { raw: json!({"server_url": "http://a/v1", "model": "m", "credential_source": "profile_file", "api_key_source": "file"}) };
		let mut draft = AiDraft::from_saved(&own, "", "");
		assert_eq!((draft.service(), draft.key.clone()), (OWN, KeyChoice::Keep));
		assert!(!draft.set_server("http://a/v1") && draft.set_server("http://b/v1"));
		assert_eq!(draft.key, KeyChoice::NoKey);
		draft.set_service(0, &own);
		assert!(draft.body(&own).get("server_url").is_none());
		draft.key = KeyChoice::Pasted("sk-secret".into());
		draft.set_service(OWN, &own);
		assert_eq!((draft.model.as_str(), draft.key.clone()), ("m", KeyChoice::Keep));
		assert!(!format!("{:?}", OwnAsk { address: "x".into(), key: KeyChoice::Pasted("sk-secret".into()) }).contains("sk-secret"));
	}

	#[test]
	fn a_chatgpt_plan_needs_no_key_and_offers_its_own_models() {
		let saved = saved();
		let mut draft = AiDraft::from_saved(&saved, "", "");
		draft.key = KeyChoice::ChatGpt;
		let body = draft.body(&saved);
		assert_eq!((&body["api_key_source"], &body["api_key_env"], &body["api_key"]), (&json!("chatgpt"), &Value::Null, &Value::Null));

		// ログインが切れていても、選んだ物を変えたことにはしない。
		let on_plan = AiSetup { raw: json!({"model": "gpt-6.2-sol", "api_key_source": "chatgpt", "credential_source": "missing"}) };
		let mut links = Links { ai: Some(on_plan.clone()), ai_draft: Some(AiDraft::from_saved(&on_plan, "", "")), ..Default::default() };
		assert!(!links.ai_dirty("", "") && !on_plan.has_key());
		assert_eq!(links.models()[0].0, SERVICES[0].models[0]);
		let ready = parse_plan(&json!({"state": "ready", "account": "us…@example.com", "error": null}));
		links.apply(SetupEvent::Plan(ready.clone()), "", "");
		links.apply(SetupEvent::PlanModels(vec![("gpt-x".into(), "GPT X".into())]), "", "");
		links.apply(SetupEvent::Plan(ready), "", "");
		assert_eq!(links.models(), [("gpt-x", "GPT X")]);
		links.apply(SetupEvent::Plan(parse_plan(&json!({"state": "expired"}))), "", "");
		assert_eq!((links.plan.state, links.models()[0].0), (PlanState::Expired, SERVICES[0].models[0]));

		let draft = links.ai_draft.as_mut().unwrap();
		draft.set_service(1, &on_plan);
		assert_eq!(draft.key, KeyChoice::Environment);
		draft.set_service(0, &on_plan);
		assert_eq!(draft.key, KeyChoice::ChatGpt);
	}

	#[test]
	fn reloading_keeps_unsaved_input_and_saving_accepts_the_result() {
		let mut links = Links::default();
		links.apply(SetupEvent::Ai(Box::new(saved())), "", "");
		links.ai_draft.as_mut().unwrap().name = "新しい名前".into();
		links.apply(SetupEvent::Ai(Box::new(saved())), "", "");
		assert!(links.ai_dirty("", ""));
		links.saving = true;
		links.apply(SetupEvent::Ai(Box::new(saved())), "", "");
		assert!(!links.ai_dirty("", ""));
	}

	#[test]
	fn service_follows_the_model_name() {
		for (i, service) in SERVICES.iter().enumerate() {
			assert!(service.models.iter().all(|m| service_of(m) == i), "{}", service.name);
		}
	}

	#[test]
	fn a_new_name_forgets_the_old_sign_in_and_asks_for_no_restart() {
		let setup = |moderator: &str| parse_twitch(&json!({"broadcaster": "usagi", "moderator": moderator}));
		let mut links = Links::default();
		links.apply(SetupEvent::Twitch(setup("usagi")), "", "");
		links.apply(SetupEvent::Authorized(0, true, None), "", "");
		links.apply(SetupEvent::Authorized(1, true, None), "", "");
		links.apply(SetupEvent::Twitch(setup("cohost")), "", "");
		links.apply(SetupEvent::Saved(false), "", "");
		assert_eq!((links.authorized, links.waiting_restart), ([Some(true), None], false));
		links.apply(SetupEvent::Authorized(1, false, Some("usagi".into())), "", "");
		assert!(links.twitch_missing() && links.others[1].is_some());
	}

	#[test]
	fn a_finished_sign_in_is_not_pending() {
		let (session, authorized) = parse_session(&json!({"status": "authorized", "user_code": "ABCD"}));
		assert!(!session.pending && authorized && session.error.is_none());
		let (session, authorized) = parse_session(&json!({"status": "expired"}));
		assert!(!session.pending && !authorized && session.error.is_some());
	}
}
