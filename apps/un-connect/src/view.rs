//! 「できること」「つなぐ相手」「設定」の、画面に出す事実と操作の中身。

use crate::backend::{BackendCmd, LogLevel, ManagedApp};
use crate::i18n::Msg;
use crate::mic::{MicCmd, MicEvent, MicStage};
use crate::recipes::{RECIPES, RecipeEntry, TwitchTrialKind, build_trial_inputs, find_installed_graph_index, install_text_into_dir};
use crate::score::{self, Lane};
use crate::setup::{AiDraft, AiProblem, DEFAULT_BASE_KEY, KeyChoice, OwnModels, PlanAct, PlanState, AppMove, SetupCmd, SetupEvent, valid_login};
use crate::state::{Action, AppState, ClipOp, FieldId, LogFilter, Tab};
use crate::history::{Past, PastCmd, PastEvent};
use crate::prep::PrepAct;
use crate::stage::{EFFECTS, Look, NOTICES, StageAct, StageCmd, StageEvent};
use crate::words::{Word, WordCmd, WordEvent};
use std::path::PathBuf;
use unuit_ui::Field;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Partner {
	Twitch,
	Ai,
	/// 自分の声を届けるマイク。
	Mic,
	Speech,
	Obs,
	Avatar,
	Motion,
	Vet,
	/// 本体の設定に登録された、そのほかのアプリ。
	App(usize),
}

impl Partner {
	/// レシピの `requires` の名前から。相手の要らないものは `None`。
	pub fn of_requirement(name: &str) -> Option<Self> {
		Some(match name {
			"Twitch" => Self::Twitch,
			"AI" => Self::Ai,
			"Mic" => Self::Mic,
			"TTS" => Self::Speech,
			"OBS" => Self::Obs,
			"UNA" => Self::Avatar,
			_ => return None,
		})
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Can {
	/// 入っている仕組み。`flow_files` の番号。
	Flow(usize),
	/// 足せる仕組み。`RECIPES` の番号。
	Recipe(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pref {
	Look,
	Start,
	Profiles,
	/// 前の内容へ戻す。
	History,
	Records,
	About,
}

/// 確かめられた良い状態、手当ての要る状態、使っていない・まだ分からない状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
	Good,
	Need,
	Off,
}

pub struct Gesture {
	pub label: Msg,
	pub intent: &'static str,
}

/// 報酬で選べる身ぶり。Flowgraph の `AvatarIntent` として書き込む。
pub const GESTURES: [Gesture; 4] = [
	Gesture { label: Msg::GestureNod, intent: r#"{ kind = "head_nod", count = 2, intensity = 0.6, duration_ms = 900 }"# },
	Gesture { label: Msg::GestureShake, intent: r#"{ kind = "head_shake", count = 2, intensity = 0.6, duration_ms = 900 }"# },
	Gesture { label: Msg::GestureSmile, intent: r#"{ kind = "expression", name = "happy", intensity = 0.8, duration_ms = 2500, curve = "hold" }"# },
	Gesture {
		label: Msg::GestureSurprise,
		intent: r#"{ kind = "expression", name = "surprised", intensity = 0.8, duration_ms = 1800, curve = "hold" }"#,
	},
];

/// 構成ファイルから読んだ、1つの仕組みの姿。
#[derive(Clone, Debug, Default)]
pub struct FlowInfo {
	pub title: String,
	pub description: String,
	pub lanes: Vec<Lane>,
	/// 画面から起こせる入口（完全名）。
	pub reward_node: Option<String>,
}

impl FlowInfo {
	pub fn read(fq: &str, raw: &str) -> Self {
		let meta = raw.parse::<toml::Table>().ok().and_then(|doc| doc.get("meta").and_then(toml::Value::as_table).cloned()).unwrap_or_default();
		let text = |key: &str| meta.get(key).and_then(toml::Value::as_str).unwrap_or_default().trim().to_string();
		Self {
			title: text("title"),
			description: text("description"),
			lanes: score::lanes_in_flow(raw),
			reward_node: score::entry_nodes(raw).into_iter().find(|(lane, _)| *lane == Lane::Reward).map(|(_, id)| format!("{fq}::{id}")),
		}
	}
}

impl LogFilter {
	pub fn shows(self, level: LogLevel) -> bool {
		match self {
			Self::Notable | Self::All => true,
			Self::Warn => level != LogLevel::Info,
			Self::Error => level == LogLevel::Error,
		}
	}
}

impl AppState {
	// ───── 共通 ─────

	pub fn list_scroll(&self) -> f32 {
		self.list_scrolls[Self::tab_index(self.tab)]
	}

	/// いま文字を受け取る欄。
	pub fn text_field(&mut self) -> Option<&mut Field> {
		if self.cmd_palette_open {
			self.cmd_palette_field.as_mut()
		} else if self.quick_add_open {
			self.quick_add_field.as_mut()
		} else {
			self.active_field.as_mut().map(|(_, field)| field)
		}
	}

	/// 探す言葉が変わったら、一番上から選び直す。
	pub fn reset_search_pick(&mut self) {
		if self.cmd_palette_open {
			self.cmd_palette_selected = 0;
		} else if self.quick_add_open {
			self.quick_add_selected = 0;
		} else if matches!(self.active_field, Some((FieldId::LogSearch, _))) {
			self.set_current_scroll(0.0);
		}
	}

	/// 欄の中身。編集中なら、確定前の文字も含む。
	pub fn field_text(&self, id: FieldId) -> String {
		if let Some((active, field)) = &self.active_field
			&& *active == id
		{
			return field.display().text.into_owned();
		}
		match id {
			FieldId::NodeProp(_) => String::new(),
			FieldId::FlowTitle => self.open_title(),
			FieldId::Login(i) => self.links.logins[i].clone(),
			FieldId::AiName => self.links.ai_draft.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
			FieldId::AiServer => self.links.ai_draft.as_ref().and_then(|d| d.server.clone()).unwrap_or_default(),
			FieldId::TrialName => self.trial.actor_name.clone(),
			FieldId::TrialViewers => self.trial.viewers.to_string(),
			FieldId::TrialRewardTitle => self.trial.reward_title.clone(),
			FieldId::TrialMessage => self.trial.text.clone(),
			FieldId::TrialTtsText => self.trial_tts_text.clone(),
			FieldId::NewProfileLabel => self.new_profile_label.clone(),
			FieldId::LogSearch => self.log_search.clone(),
			FieldId::WordSurface => self.words.surface.clone(),
			FieldId::WordReading => self.words.reading.clone(),
			FieldId::Prep(field) => self.prep_text(field),
			FieldId::StageColor(i) => self.stage.look.as_ref().map(|look| look.color(i).to_string()).unwrap_or_default(),
		}
	}

	pub fn api_url(&self) -> String {
		format!("http://127.0.0.1:{}/api/v1/control", self.settings.api_port)
	}

	pub fn output_url(&self) -> String {
		format!("http://127.0.0.1:{}/obs", self.settings.api_port)
	}

	pub fn profile_label(&self) -> String {
		self.links.profiles.iter().find(|p| p.active).map_or_else(|| self.profile_id.clone(), |p| p.label.clone())
	}

	pub fn theme_label(&self) -> Msg {
		use crate::theme::ThemePreference as T;
		match self.theme_pref {
			T::AnnularEclipse => Msg::SettingsThemeAnnular,
			T::MidnightSun => Msg::SettingsThemeMidnight,
			T::LunarEclipse => Msg::SettingsThemeLunar,
			T::System | T::Unknown(_) => Msg::SettingsThemeSystem,
		}
	}

	// ───── つなぐ相手 ─────

	pub fn partners(&self) -> Vec<Partner> {
		let mut all = vec![Partner::Twitch, Partner::Ai, Partner::Mic, Partner::Speech, Partner::Obs, Partner::Avatar, Partner::Motion, Partner::Vet];
		// 上の相手と同じアプリは、二度並べない。
		let named = ["obs", "avatar", "motion", "unvet"];
		all.extend(self.api.managed_apps.iter().enumerate().filter_map(|(i, app)| {
			let id = app.id.to_ascii_lowercase();
			(!self.speaks(app) && !named.iter().any(|n| id.contains(n))).then_some(Partner::App(i))
		}));
		all
	}

	/// この相手の、登録してあるアプリ。
	pub fn partner_apps(&self, partner: Partner) -> Vec<usize> {
		let named = |name: &str| (0..self.api.managed_apps.len()).filter(|i| self.api.managed_apps[*i].id.to_ascii_lowercase().contains(name)).collect();
		match partner {
			Partner::Speech => (0..self.api.managed_apps.len()).filter(|i| self.speaks(&self.api.managed_apps[*i])).collect(),
			Partner::Obs => named("obs"),
			Partner::Avatar => named("avatar"),
			Partner::Motion => named("motion"),
			Partner::Vet => named("unvet"),
			Partner::App(i) => vec![i],
			Partner::Twitch | Partner::Ai | Partner::Mic => Vec::new(),
		}
	}

	pub fn move_app(&mut self, id: String, name: String, step: AppMove) {
		let msg = if step == AppMove::Open { Msg::ToastStartingApp } else { Msg::ToastClosingApp };
		(self.toast, self.toast_action) = (Some(self.tr(msg).replace("{name}", &name)), None);
		self.setup(SetupCmd::App(id, name, step));
	}

	fn app_moved(&mut self, name: String, step: AppMove, result: Result<(), String>) {
		let level = if result.is_ok() { LogLevel::Info } else { LogLevel::Warn };
		self.push_log(level, format!("App {name} {step:?}: {result:?}"));
		if let Err(reason) = result {
			let msg = if step == AppMove::Open { Msg::ToastAppNotOpened } else { Msg::ToastAppNotClosed };
			let text = self.tr(msg).replace("{name}", &name).replace("{reason}", &self.reason(&reason));
			self.note(true, &text);
			(self.toast, self.toast_action) = (Some(text), None);
		} else {
			let done = match step {
				AppMove::Open => Msg::RecAppOpen,
				AppMove::Close => Msg::RecAppClose,
				AppMove::Reopen => Msg::RecAppReopen,
			};
			self.note(false, &self.tr(done).replace("{name}", &name));
		}
	}

	pub fn partner_name(&self, partner: Partner) -> String {
		match partner {
			Partner::Twitch => "Twitch".into(),
			Partner::Ai => match self.links.ai.as_ref().map(|ai| ai.name()) {
				Some(name) if !name.is_empty() => format!("AI · {name}"),
				_ => "AI".into(),
			},
			Partner::Mic => self.tr(Msg::MicName).into(),
			Partner::Speech => self.tr(Msg::LaneSpeech).into(),
			Partner::Obs => "OBS".into(),
			Partner::Avatar => "U.N. Avatar".into(),
			Partner::Motion => "U.N. Motion".into(),
			Partner::Vet => "U.N. Virtual Eye Tracker".into(),
			Partner::App(i) => self.api.managed_apps.get(i).map(|app| app.label.clone()).unwrap_or_default(),
		}
	}

	/// 読み上げに使うアプリか。
	pub fn speaks(&self, app: &ManagedApp) -> bool {
		let name = format!("{} {}", app.id, app.label).to_ascii_lowercase();
		["coeiroink", "voicevox", "voicepeak", "aivis", "bouyomi"].iter().any(|engine| name.contains(engine))
	}

	pub fn has_speech_node(&self) -> bool {
		self.entry_nodes.contains_key(&Lane::Speech)
	}

	pub fn partner_state(&self, partner: Partner) -> (Dot, String) {
		let say = |dot, msg| (dot, self.tr(msg).to_string());
		if !self.api.online {
			return say(Dot::Off, Msg::StateUnknown);
		}
		let running = |on| if on { say(Dot::Good, Msg::StateRunning) } else { say(Dot::Off, Msg::StateStopped) };
		match partner {
			Partner::Twitch => match &self.links.twitch {
				None => say(Dot::Off, Msg::StateChecking),
				Some(t) if t.broadcaster.is_empty() => {
					// 使う仕組みがなければ、設定がないのは問題ではない。
					let used = self.configured_lanes.iter().any(|l| matches!(l, Lane::Chat | Lane::Reward | Lane::Reply));
					say(if used { Dot::Need } else { Dot::Off }, if used { Msg::StateNeedsSetup } else { Msg::StateUnused })
				}
				Some(t) if t.restart_required => say(Dot::Need, Msg::StateNeedsRestart),
				Some(_) if self.links.twitch_ready() => {
					let failing = self.faulty_lanes().iter().any(|l| matches!(l, Lane::Chat | Lane::Reward | Lane::Reply));
					say(if failing { Dot::Need } else { Dot::Good }, if failing { Msg::LaneNoteCut } else { Msg::StateAuthorized })
				}
				Some(_) if self.links.authorized.contains(&None) => say(Dot::Off, Msg::StateChecking),
				Some(_) => say(Dot::Need, Msg::StateNeedsAuth),
			},
			Partner::Ai => match &self.links.ai {
				None => say(Dot::Off, Msg::StateChecking),
				Some(ai) if !ai.configured() => {
					let used = self.configured_lanes.contains(&Lane::Ai);
					say(if used { Dot::Need } else { Dot::Off }, if used { Msg::StateNeedsSetup } else { Msg::StateUnused })
				}
				Some(ai) if !ai.has_key() => say(Dot::Need, if ai.on_plan() { Msg::StateNeedsAuth } else { Msg::StateNeedsKey }),
				Some(_) if self.faulty_lanes().contains(&Lane::Ai) => say(
					Dot::Need,
					match self.ai_fault() {
						Some(Msg::AiFaultPlan) => Msg::StatePlanLimit,
						Some(Msg::AiFaultQuota) => Msg::StateQuota,
						Some(Msg::AiFaultLogin) => Msg::StateNeedsAuth,
						_ => Msg::StateAiFailed,
					},
				),
				Some(_) if self.api.paused => say(Dot::Off, Msg::LiveAiOff),
				Some(_) => say(Dot::Good, Msg::StateReady),
			},
			Partner::Mic => match self.mic.as_ref().map(|mic| (&mic.stage, mic.percent())) {
				_ if !self.configured_lanes.contains(&Lane::Voice) => say(Dot::Off, Msg::StateUnused),
				Some((MicStage::Failed(_), _)) => say(Dot::Need, Msg::MicFailed),
				_ if self.api.voice_failed => say(Dot::Need, Msg::MicFailed),
				Some((MicStage::Downloading(..), Some(percent))) => (Dot::Off, self.tr(Msg::MicPreparingPercent).replace("{percent}", &percent.to_string())),
				Some((MicStage::Listening, _)) if self.api.voice_muted => say(Dot::Off, Msg::LiveMicOff),
				Some((MicStage::Listening, _)) if !self.score.heard.is_empty() => say(Dot::Good, Msg::MicHearing),
				Some((MicStage::Listening, _)) => say(Dot::Off, Msg::MicSpeak),
				_ => say(Dot::Off, Msg::MicPreparing),
			},
			Partner::Speech => {
				if self.score.faults.contains_key(&Lane::Speech) {
					say(Dot::Need, Msg::StepSpeechFailed)
				} else if self.score.spoke {
					say(Dot::Good, Msg::StateSpoke)
				} else if self.has_speech_node() {
					say(Dot::Off, Msg::StateUntested)
				} else {
					say(Dot::Off, Msg::StateUnused)
				}
			}
			Partner::Obs if self.stage.default_size => say(Dot::Need, Msg::StateObsSize),
			Partner::Obs if self.stage.watched => say(Dot::Good, Msg::StageWatched),
			Partner::Obs => running(self.suite.obs.running),
			Partner::Avatar => running(self.suite.avatar.running),
			Partner::Motion if self.api.local_motion == Some(false) => say(Dot::Need, Msg::SuiteCheck),
			Partner::Motion => running(self.suite.motion.running),
			Partner::Vet => running(self.suite.vet.running),
			Partner::App(i) => running(self.api.managed_apps.get(i).is_some_and(|app| app.running)),
		}
	}

	/// 選んだ相手。選んでいなければ、手当ての要る相手を先に見せる。
	pub fn current_partner(&self) -> Partner {
		let all = self.partners();
		self.partner
			.filter(|p| all.contains(p))
			.or_else(|| all.iter().copied().find(|p| self.partner_state(*p).0 == Dot::Need))
			.unwrap_or(Partner::Twitch)
	}

	pub fn partners_answer(&self) -> (String, String) {
		if !self.api.online && self.is_running() {
			return (self.tr(Msg::LiveStartingTitle).into(), self.tr(Msg::LiveStartingSub).into());
		}
		if !self.api.online {
			return (self.tr(Msg::PartnersOffTitle).into(), self.tr(Msg::PartnersOffSub).into());
		}
		if self.links.twitch.is_none() {
			return (self.tr(Msg::PartnersCheckingTitle).into(), self.tr(Msg::PartnerLoading).into());
		}
		let needs: Vec<Partner> = self.partners().into_iter().filter(|p| self.partner_state(*p).0 == Dot::Need).collect();
		match needs.as_slice() {
			[] => (self.tr(Msg::PartnersGoodTitle).into(), self.tr(Msg::PartnersGoodSub).into()),
			[Partner::Motion] if self.api.local_motion == Some(false) => (self.tr(Msg::SuiteCheck).into(), self.tr(Msg::PartnersNeedSub).into()),
			[one] => (self.tr(Msg::PartnersOneTitle).replace("{name}", &spaced(self.partner_name(*one))), self.tr(Msg::PartnersNeedSub).into()),
			many => (self.tr(Msg::PartnersManyTitle).replace("{count}", &many.len().to_string()), self.tr(Msg::PartnersNeedSub).into()),
		}
	}

	fn setup(&mut self, cmd: SetupCmd) {
		if !self.preview_mode {
			self.pending_setup.push(cmd);
		}
	}

	/// 設定の画面を開いた時に、保存されている内容を読み直す。
	pub fn load_setup(&mut self) {
		if self.api.online {
			self.setup(SetupCmd::Load);
			self.load_past();
		}
	}

	/// 画面へ入るたびに読む。ほかの画面で保存した分も、すぐ並ぶ。
	fn load_past(&mut self) {
		if self.pref == Pref::History && self.api.online {
			self.setup(SetupCmd::Past(PastCmd::Load));
		}
	}

	/// 書かれている名前。投稿用が空なら、配信者と同じ名前を使う。
	fn logins(&self) -> [String; 2] {
		let [a, b] = [0, 1].map(|i| self.field_text(FieldId::Login(i)).trim().to_ascii_lowercase());
		if b.is_empty() { [a.clone(), a] } else { [a, b] }
	}

	pub fn twitch_dirty(&self) -> bool {
		let [a, b] = self.logins();
		self.links.twitch_dirty([&a, &b])
	}

	pub fn twitch_problem(&self) -> Option<Msg> {
		(!self.logins().iter().all(|login| valid_login(login))).then_some(Msg::TwitchBadName)
	}

	pub fn ai_dirty(&self) -> bool {
		let typing = self.links.ai_draft.as_ref().is_some_and(|d| {
			d.name != self.field_text(FieldId::AiName) || d.server.as_ref().is_some_and(|server| server != self.field_text(FieldId::AiServer).trim())
		});
		typing || self.links.ai_dirty(self.tr(Msg::AiDefaultName), self.tr(Msg::AiDefaultRole))
	}

	pub fn ai_problem(&self) -> Option<Msg> {
		if self.field_text(FieldId::AiName).trim().is_empty() {
			return Some(Msg::AiNoName);
		}
		let draft = self.links.ai_draft.as_ref()?;
		// ログインの前に切り替えると、AI が止まる。切り替えた後の期限切れでは、ほかの変更を止めない。
		if draft.key == KeyChoice::ChatGpt && self.links.plan.state != PlanState::Ready && !self.links.ai.as_ref().is_some_and(|ai| ai.on_plan()) {
			return Some(Msg::AiPlanFirst);
		}
		draft.problem().map(|p| match p {
			AiProblem::Name => Msg::AiNoName,
			AiProblem::Server => Msg::AiNoServer,
			AiProblem::Model => Msg::AiNoModel,
			AiProblem::Triggers => Msg::AiNoTrigger,
		})
	}

	fn revert_ai(&mut self) {
		self.active_field = None;
		self.editing_role = false;
		self.links.own_models = OwnModels::Unasked;
		if let Some(saved) = &self.links.ai {
			self.links.ai_draft = Some(AiDraft::from_saved(saved, self.i18n.tr(Msg::AiDefaultName), self.i18n.tr(Msg::AiDefaultRole)));
		}
		self.links.error = None;
	}

	/// 長い文章は、使い慣れた編集アプリで書く。保存すると下書きへ戻ってくる。
	fn edit_role(&mut self) {
		let Some(draft) = &self.links.ai_draft else { return };
		let path = std::env::temp_dir().join(format!("un-connect-ai-role-{}.txt", std::process::id()));
		if let Err(e) = std::fs::write(&path, draft.role.replace('\n', "\r\n")) {
			self.push_log(LogLevel::Error, format!("Cannot write {}: {e}", path.display()));
			self.toast = Some(self.tr(Msg::SetupFailed).to_string());
			return;
		}
		self.editing_role = true;
		self.setup(SetupCmd::WatchRole(path.clone()));
		self.pending_cmds.push(BackendCmd::EditText(path));
	}

	pub fn setup_event(&mut self, event: SetupEvent) {
		if let SetupEvent::Words(event) = event {
			return self.word_event(event);
		}
		if let SetupEvent::Mic(event) = event {
			return self.mic_event(event);
		}
		if let SetupEvent::Past(event) = event {
			return self.past_event(event);
		}
		if let SetupEvent::Stage(event) = event {
			return self.stage_event(event);
		}
		if let SetupEvent::Prep(event) = event {
			return self.prep_event(event);
		}
		if let SetupEvent::Recap(event) = event {
			return self.recap_event(event);
		}
		if let SetupEvent::App(name, step, result) = event {
			return self.app_moved(name, step, result);
		}
		if matches!(event, SetupEvent::Authorized(0, true, _)) && self.tab == Tab::Prepare {
			// 報酬を変える許可が付いたかを、読み直して確かめる。
			self.apply(Action::Prep(PrepAct::LoadRewards));
		}
		if matches!(event, SetupEvent::Saved(false)) {
			self.toast = Some(self.tr(Msg::ToastSaved).to_string());
		}
		if let SetupEvent::PlanLeft(confirmed) = event {
			self.toast = Some(self.tr(if confirmed { Msg::AiPlanLeft } else { Msg::AiPlanLeftUnsure }).to_string());
		}
		if let SetupEvent::Plan(plan) = &event
			&& (plan.state, self.links.plan.state) == (PlanState::Ready, PlanState::Waiting)
		{
			self.toast = Some(self.tr(Msg::AiPlanWelcome).to_string());
		}
		if matches!(event, SetupEvent::Role(_)) {
			self.toast = Some(self.tr(Msg::AiRoleTaken).to_string());
		}
		let (name, role) = (self.tr(Msg::AiDefaultName).to_string(), self.tr(Msg::AiDefaultRole).to_string());
		self.links.apply(event, &name, &role);
	}

	pub fn import_profile(&mut self, path: std::path::PathBuf) {
		self.links.importing = crate::setup::Importing::Busy;
		self.setup(SetupCmd::Import(path));
	}

	/// 本体が配線のファイルを書き換えた。書きかけが無ければ、開いている配線も読み直す。
	fn flows_rewritten(&mut self) {
		self.rescan_flows();
		if self.active_doc.as_ref().is_some_and(|d| !d.is_dirty()) {
			self.load_graph(self.selected_graph, false);
		}
	}

	// ───── マイク ─────

	fn mic_event(&mut self, event: MicEvent) {
		match event {
			MicEvent::Setup(setup) => self.mic = setup,
			MicEvent::Rewired => {
				self.mic_error = None;
				self.score.heard.clear();
				self.flows_rewritten();
			}
			MicEvent::Failed(reason) => self.mic_error = Some(reason),
		}
	}

	/// 用意が終わるまで、進みを見る。
	pub fn load_mic(&mut self) {
		self.setup(SetupCmd::Mic(MicCmd::Load));
	}

	fn mic_action(&mut self, action: Action) -> bool {
		match action {
			Action::RetryMic => {
				if let Some(mic) = &mut self.mic {
					mic.stage = MicStage::Waiting;
					let name = mic.source.clone();
					self.setup(SetupCmd::Mic(MicCmd::Use(name)));
				}
			}
			Action::SetupMic => {
				if self.add_recipe("ai-hears-voice").is_some() {
					self.after_adding(&["AI"]);
					self.load_mic();
				}
			}
			Action::UseMic(i) => {
				let name = self.mic.as_ref().and_then(|mic| mic.devices.get(i.wrapping_sub(1))).cloned();
				if let Some(name) = name.or_else(|| (i == 0).then(String::new)) {
					if let Some(mic) = &mut self.mic {
						(mic.source, mic.stage) = (name.clone(), MicStage::Waiting);
					}
					self.setup(SetupCmd::Mic(MicCmd::Use(name)));
				}
			}
			_ => return false,
		}
		true
	}

	// ───── 配信に重ねる画面 ─────

	pub fn load_stage(&mut self) {
		self.setup(SetupCmd::Stage(StageCmd::Load));
	}

	fn stage_event(&mut self, event: StageEvent) {
		match event {
			StageEvent::Now { look, watched, default_size, own, pages } => {
				(self.stage.watched, self.stage.default_size) = (watched, default_size);
				self.stage.pages = pages;
				if self.stage.saving == 0 {
					self.stage.own = own;
					self.stage.look = Some(look);
				}
			}
			StageEvent::Saved => self.stage.saving = self.stage.saving.saturating_sub(1),
			StageEvent::Done => {
				self.stage.error = None;
				self.load_stage();
			}
			StageEvent::Folder(folder) => {
				self.pending_cmds.push(BackendCmd::OpenPath(folder.into()));
				self.load_stage();
			}
			StageEvent::Failed(reason) => {
				// 検索から出した時は、この画面が見えていない。
				self.toast = Some(if reason.is_empty() || !self.i18n.is_japanese() { self.tr(Msg::StageFailed).to_string() } else { reason.clone() });
				self.toast_action = None;
				self.stage.error = Some(reason);
			}
		}
	}

	fn save_look(&mut self, look: Look) {
		self.stage.look = Some(look.clone());
		if !self.preview_mode {
			self.stage.saving += 1;
		}
		self.setup(SetupCmd::Stage(StageCmd::Save(look)));
	}

	pub fn commit_stage_color(&mut self, i: usize, text: &str) {
		let Some(now) = &self.stage.look else { return };
		match now.with_color(i, text) {
			Some(look) if look != *now => self.save_look(look),
			Some(_) => {}
			None => self.toast = Some(self.tr(Msg::StageColorBad).to_string()),
		}
	}

	fn stage_action(&mut self, action: Action) -> bool {
		let Action::Stage(act) = action else { return false };
		if let Some(look) = self.stage.look.as_ref().and_then(|look: &Look| look.with(act)) {
			self.save_look(look);
			return true;
		}
		if let Some(own) = self.stage.own.with(act) {
			self.stage.own = own.clone();
			if !self.preview_mode {
				self.stage.saving += 1;
			}
			self.setup(SetupCmd::Stage(StageCmd::SaveOwn(own)));
			return true;
		}
		let page = |i: usize| self.stage.pages.get(i).map(|page| page.name.clone()).unwrap_or_default();
		let cmd = match act {
			StageAct::NewPage(from_look) => StageCmd::Folder("pages", serde_json::json!({"from_look": from_look})),
			StageAct::PageFolder(i) => StageCmd::Folder("pages/folder", serde_json::json!({"name": page(i)})),
			StageAct::Publish(i) => StageCmd::Post("pages/publish", serde_json::json!({"name": page(i)})),
			StageAct::PageSample(i) => {
				let name: String = page(i).bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
				self.pending_cmds.push(BackendCmd::OpenPath(format!("{}/preview?page={name}", self.output_url()).into()));
				return true;
			}
			StageAct::Try(i) => {
				let text = [Msg::TryFollow, Msg::TrySub, Msg::TryGift, Msg::TryCheer, Msg::TryRaid, Msg::TryReward][i];
				let (kind, label) = NOTICES[i];
				StageCmd::Post("try", serde_json::json!({"kind": kind, "label": label, "text": self.tr(text)}))
			}
			StageAct::Effect(i) => StageCmd::Post("effect", serde_json::json!({"name": EFFECTS[i]})),
			StageAct::Again => StageCmd::Post("again", serde_json::json!({})),
			StageAct::Stop => StageCmd::Post("stop", serde_json::json!({})),
			StageAct::Folder => StageCmd::Folder("folder", serde_json::json!({})),
			StageAct::Sample => {
				self.pending_cmds.push(BackendCmd::OpenPath(format!("{}/preview", self.output_url()).into()));
				return true;
			}
			_ => return true,
		};
		self.setup(SetupCmd::Stage(cmd));
		true
	}

	/// お知らせの仕組みが、まだ入っていなければその番号。
	pub fn missing_notices(&self) -> Option<usize> {
		let i = RECIPES.iter().position(|r| r.id == "twitch-notices")?;
		(!self.flow_files.iter().any(|f| f.fq == RECIPES[i].target_fq)).then_some(i)
	}

	// ───── 前の内容へ戻す ─────

	fn past_event(&mut self, event: PastEvent) {
		match event {
			PastEvent::List(list) => (self.past.list, self.past.working) = (Some(list), false),
			PastEvent::Restored { flow, applied, restart } => {
				self.past.error = None;
				let msg = if applied { Msg::PastDone } else { Msg::ToastRejected };
				(self.toast, self.toast_action) = (Some(self.tr(msg).to_string()), None);
				self.links.waiting_restart |= restart;
				if flow {
					self.flows_rewritten();
				} else {
					self.setup(SetupCmd::Load);
				}
			}
			PastEvent::Failed(reason) => (self.past.error, self.past.working) = (Some(reason), false),
		}
	}

	/// 控えの題名。消えた仕組みは、用意済みの一覧から名前を探す。
	pub fn past_title(&self, past: &Past) -> String {
		let Some(fq) = &past.flow else { return self.tr(Msg::PastSettings).to_string() };
		if let Some(index) = self.flow_files.iter().position(|f| f.fq == *fq) {
			return self.flow_title(index);
		}
		let recipe = RECIPES.iter().find(|r| fq.split('/').any(|part| part == r.id));
		recipe.map_or_else(|| crate::flowgraph::prettify_slug(fq), |r| (if self.i18n.is_japanese() { r.title_ja } else { r.title_en }).to_string())
	}

	pub fn past_note(&self, past: &Past) -> String {
		let change = match (&past.flow, past.nodes_now) {
			(None, _) => return past.when(),
			(Some(_), None) => self.tr(Msg::PastGone).to_string(),
			(Some(_), Some(now)) if now == past.nodes_then => self.tr(Msg::PastSame).replace("{now}", &now.to_string()),
			(Some(_), Some(now)) => self.tr(Msg::PastNodes).replace("{now}", &now.to_string()).replace("{then}", &past.nodes_then.to_string()),
		};
		format!("{}  ·  {change}", past.when())
	}

	fn past_action(&mut self, action: Action) -> bool {
		let Action::RestorePast(i) = action else { return false };
		if let Some(past) = self.past.list.as_ref().and_then(|list| list.get(i)).cloned().filter(|_| !self.past.working) {
			self.past.working = true;
			self.setup(SetupCmd::Past(PastCmd::Restore(past)));
		}
		true
	}

	// ───── 読み方の辞書 ─────

	fn word_event(&mut self, event: WordEvent) {
		match event {
			WordEvent::Book(book) => self.words.book = Some(book),
			WordEvent::Saved(surface, reading) => {
				self.words.saving = false;
				self.words.error = None;
				self.toast = Some(self.tr(Msg::WordSaved).replace("{word}", &surface).replace("{reading}", &reading));
				self.toast_action = Some((self.tr(Msg::WordHear).to_string(), Action::TryWord));
				// 書いている途中に終わっても、次の言葉は消さない。
				if self.typed_word() == [surface.as_str(), reading.as_str()].map(str::to_string) {
					let writing = matches!(self.active_field, Some((FieldId::WordSurface | FieldId::WordReading, _)));
					self.clear_word(writing && !self.words.fixing);
				}
				self.words.fixing = false;
				self.words.learned = surface;
			}
			WordEvent::Removed(word) => {
				self.words.saving = false;
				self.words.error = None;
				self.toast = Some(self.tr(Msg::WordRemoved).replace("{word}", &word.surface));
				self.toast_action = Some((self.tr(Msg::ActionUndoIt).to_string(), Action::RestoreWord));
				self.words.removed = Some(word);
			}
			WordEvent::Rewired => {
				self.flows_rewritten();
			}
			WordEvent::Failed(reason) => {
				self.words.saving = false;
				self.words.error = Some(reason);
			}
		}
	}

	/// 書かれている [言葉, 読み方]。欄を離れる前でも読める。
	pub fn typed_word(&self) -> [String; 2] {
		[FieldId::WordSurface, FieldId::WordReading].map(|id| crate::words::tidy(&self.field_text(id)))
	}

	/// 書いた言葉に当てはまる行。何も書いていなければ全部。
	pub fn shown_words(&self) -> Vec<(usize, &Word)> {
		let typed = self.typed_word()[0].to_lowercase();
		let words = self.words.book.iter().flat_map(|b| &b.words).enumerate();
		words.filter(|(_, w)| w.surface.to_lowercase().contains(&typed) || w.reading.contains(&typed)).collect()
	}

	/// 欄で Enter を押した。読み方を足している間は、手を離さずに続けられる。
	pub fn enter_field(&mut self) {
		let id = self.active_field.as_ref().map(|(id, _)| *id);
		self.commit_active_field();
		match id {
			Some(FieldId::WordSurface) => self.apply(Action::FocusField(FieldId::WordReading)),
			Some(FieldId::WordReading) if self.typed_word().iter().all(|t| !t.is_empty()) => {
				self.apply(Action::SaveWord);
				if !self.words.fixing {
					self.apply(Action::FocusField(FieldId::WordSurface));
				}
			}
			Some(FieldId::AiServer) => self.apply(Action::AskModels),
			_ => {}
		}
	}

	/// 欄を空にする。続けて書くなら、言葉の欄へ戻す。
	fn clear_word(&mut self, write_next: bool) {
		self.active_field.take_if(|(id, _)| matches!(id, FieldId::WordSurface | FieldId::WordReading));
		(self.words.surface, self.words.reading, self.words.error) = Default::default();
		if write_next {
			self.apply(Action::FocusField(FieldId::WordSurface));
		}
	}

	/// いまの出来事が読み上げられ、その読みを直せるか。
	pub fn can_fix_reading(&self, chain: &score::Chain) -> bool {
		self.api.online && self.has_speech_node() && chain.steps.iter().any(|s| s.lane == Lane::Speech && matches!(s.outcome, score::Outcome::Running | score::Outcome::Done))
	}

	fn word_action(&mut self, action: Action) -> bool {
		let word = |s: &Self, i: usize| s.words.book.as_ref().and_then(|b| b.words.get(i)).cloned();
		match action {
			Action::OpenWords => {
				self.apply(Action::SelectPartner(Partner::Speech));
				if self.has_speech_node() && self.api.online {
					self.apply(Action::FocusField(FieldId::WordSurface));
				}
			}
			Action::SaveWord => {
				let [surface, reading] = self.typed_word();
				if !surface.is_empty() && !reading.is_empty() && !self.words.saving {
					self.words.saving = true;
					self.setup(SetupCmd::Words(WordCmd::Save { surface, reading, label: self.tr(Msg::WordBookName).to_string() }));
				}
			}
			Action::ClearWord => self.clear_word(true),
			Action::PickWord(i) => {
				if let Some(word) = word(self, i) {
					(self.words.surface, self.words.reading) = (word.surface, word.reading);
					self.apply(Action::FocusField(FieldId::WordReading));
				}
			}
			Action::FixReading => {
				if let Some((cause, unknown)) = self.selected_chain().map(|c| (c.cause, c.spoken().is_empty())) {
					// 書いている間に次の出来事が来ても、見ている物を替えない。
					self.pinned_cause = Some(cause);
					self.clear_word(false);
					self.words.fixing = true;
					if unknown {
						self.apply(Action::FocusField(FieldId::WordSurface));
					}
				}
			}
			Action::StopFixing => {
				self.clear_word(false);
				(self.words.fixing, self.pinned_cause) = (false, None);
			}
			Action::FixWord(i) => {
				let found = self.selected_chain().and_then(|c| crate::words::candidates(c.spoken()).into_iter().nth(i));
				if let Some(surface) = found {
					let known = self.words.book.iter().flat_map(|b| &b.words).find(|w| w.surface == surface && !w.pattern);
					self.words.reading = known.map(|w| w.reading.clone()).unwrap_or_default();
					self.words.surface = surface;
					self.apply(Action::FocusField(FieldId::WordReading));
				}
			}
			Action::BackWord(i) => {
				if let Some(word) = word(self, i).filter(|w| w.before.is_some() && !self.words.saving) {
					self.words.saving = true;
					self.clear_word(false);
					self.setup(SetupCmd::Words(WordCmd::Back(word)));
				}
			}
			Action::RemoveWord(i) => {
				if let Some(word) = word(self, i).filter(|_| !self.words.saving) {
					self.words.saving = true;
					self.setup(SetupCmd::Words(WordCmd::Remove(word)));
				}
			}
			Action::RestoreWord => {
				if let Some(word) = self.words.removed.take() {
					self.words.saving = true;
					self.setup(SetupCmd::Words(WordCmd::Restore(word)));
				}
			}
			Action::TryWord => {
				if let Some(node_id) = self.entry_nodes.get(&Lane::Speech).cloned() {
					let (api_port, text) = (self.settings.api_port, self.words.learned.clone());
					self.pending_cmds.push(BackendCmd::RunPreflightTts { api_port, node_id, text });
				}
			}
			Action::ConnectWords => {
				self.setup(SetupCmd::Words(WordCmd::Connect { label: self.tr(Msg::WordBookName).to_string() }));
			}
			_ => return false,
		}
		true
	}

	/// 貼り付けた鍵。空や、鍵に見えない長い文章は受け取らない。
	pub fn take_key(&mut self, text: &str) {
		let key = text.trim();
		let plausible = (16..=400).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic());
		match &mut self.links.ai_draft {
			Some(draft) if plausible => draft.key = KeyChoice::Pasted(key.to_string()),
			_ => self.toast = Some(self.tr(Msg::AiKeyBad).to_string()),
		}
	}

	// ───── できること ─────

	/// 構成を読み直し、段・入口・題名をそろえる。
	pub fn refresh_flows(&mut self) {
		let texts: Vec<String> = self.flow_files.iter().map(|file| std::fs::read_to_string(&file.path).unwrap_or_default()).collect();
		self.flow_infos = self.flow_files.iter().zip(&texts).map(|(file, raw)| FlowInfo::read(&file.fq, raw)).collect();
		let flows: Vec<_> = texts.into_iter().enumerate().map(|(i, raw)| (self.flow_files[i].fq.clone(), self.flow_title(i), raw)).collect();
		self.flow_map = crate::flowgraph::sketch(&flows).into();
		self.configured_lanes.clear();
		self.entry_nodes.clear();
		for ((file, info), (_, _, raw)) in self.flow_files.iter().zip(&self.flow_infos).zip(&flows).filter(|((f, _), _)| f.source_label != "example") {
			self.configured_lanes.extend(&info.lanes);
			for (lane, node) in score::entry_nodes(raw) {
				self.entry_nodes.entry(lane).or_insert_with(|| format!("{}::{node}", file.fq));
			}
		}
		self.configured_lanes.sort();
		self.configured_lanes.dedup();
	}

	pub fn flow_title(&self, index: usize) -> String {
		match self.flow_infos.get(index) {
			Some(info) if !info.title.is_empty() => info.title.clone(),
			_ => self.flow_files.get(index).map(|f| crate::flowgraph::prettify_slug(&f.fq)).unwrap_or_default(),
		}
	}

	/// 開いている配線の題名。保存する前の書き換えも含む。
	pub fn open_title(&self) -> String {
		match &self.active_doc {
			Some(doc) if doc.title().is_empty() => crate::flowgraph::prettify_slug(&doc.fq),
			Some(doc) => doc.title().to_string(),
			None => self.flow_title(self.selected_graph),
		}
	}

	/// 「きっかけ → 結果」の一行。
	pub fn flow_path_text(&self, index: usize) -> String {
		let Some(info) = self.flow_infos.get(index) else { return String::new() };
		let side = |group: usize| -> String {
			let names: Vec<&str> = info.lanes.iter().filter(|l| l.group() == group).map(|l| self.tr(crate::ui::lane_name(*l))).collect();
			names.join(self.tr(Msg::ListAnd))
		};
		[side(0), side(1), side(2)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" → ")
	}

	pub fn addable_recipes(&self) -> Vec<usize> {
		(0..RECIPES.len()).filter(|i| find_installed_graph_index(&RECIPES[*i], &self.flow_files).is_none()).collect()
	}

	pub fn requires_text(&self, recipe: &RecipeEntry) -> String {
		let names: Vec<String> = recipe
			.requires
			.iter()
			.filter_map(|name| Partner::of_requirement(name))
			.map(|p| if p == Partner::Ai { "AI".into() } else { self.partner_name(p) })
			.collect();
		names.join(self.tr(Msg::ListAnd))
	}

	pub fn current_can(&self) -> Option<Can> {
		let addable = self.addable_recipes();
		let own = |i: &usize| self.flow_files.get(*i).is_some_and(|f| !f.is_module && f.source_label != "example");
		self.can
			.filter(|can| match can {
				Can::Flow(i) => own(i),
				Can::Recipe(i) => addable.contains(i),
			})
			.or_else(|| (0..self.flow_files.len()).find(own).map(Can::Flow))
			.or_else(|| addable.first().copied().map(Can::Recipe))
	}

	/// 選んだ内容を書き込んだ構成。
	fn recipe_source(&self, recipe: &RecipeEntry) -> String {
		// 聞き取りの部品は言語ごとに別。画面の言語で話すとみなす。
		if recipe.id == "ai-hears-voice" && !self.i18n.is_japanese() {
			return recipe.toml_source.replace("vosk-model-small-ja-0.22", "vosk-model-small-en-us-0.15");
		}
		if recipe.id != "channel-point-avatar" {
			return recipe.toml_source.to_string();
		}
		let base_key = self.links.ai.as_ref().map_or(DEFAULT_BASE_KEY, |ai| ai.avatar_base_key());
		reward_source(recipe.toml_source, &self.trial.reward_id, GESTURES[self.gesture].intent, base_key)
	}

	/// 新しい配線を置くフォルダー。決められなければ、理由を知らせて `None`。
	pub fn flow_home(&mut self) -> Option<PathBuf> {
		// 見本を開いているだけの時は、そこへ書き足さない。
		match (&self.profile_dir, &self.flow_root) {
			(Some(profile), _) => match crate::flowgraph::ensure_flow_dir(profile) {
				// 置き場所の指定は、本体を入れ直すまで効かない。
				Ok(added) => {
					self.links.waiting_restart |= added;
					Some(crate::flowgraph::flow_dir_of(profile))
				}
				Err(e) => {
					self.push_log(LogLevel::Error, e.clone());
					self.toast = Some(e);
					None
				}
			},
			(None, Some(root)) if self.flow_files.iter().any(|f| f.source_label != "example") => Some(root.clone()),
			_ => {
				self.toast = Some(self.tr(Msg::ToastNoProfile).to_string());
				None
			}
		}
	}

	/// 仕組みを1つ足す。足せたら、その番号。
	fn add_recipe(&mut self, id: &str) -> Option<usize> {
		let recipe = RECIPES.iter().find(|r| r.id == id)?;
		let root = self.flow_home()?;
		if let Err(e) = install_text_into_dir(&root, recipe.target_fq, &self.recipe_source(recipe)) {
			self.push_log(LogLevel::Error, e.clone());
			self.toast = Some(e);
			return None;
		}
		self.rescan_flows();
		self.push_log(LogLevel::Info, format!("Added {}", recipe.id));
		self.flow_files.iter().position(|f| f.fq == recipe.target_fq)
	}

	/// 足した後に、まだ整っていない相手がいれば、そこへの道を示す。
	fn after_adding(&mut self, requires: &[&str]) {
		if self.api.online {
			self.pending_cmds.push(BackendCmd::Reload { api_port: self.settings.api_port });
		}
		let missing = requires.iter().filter_map(|n| Partner::of_requirement(n)).find(|p| self.partner_state(*p).0 == Dot::Need);
		self.toast = Some(match (missing, self.api.online) {
			(Some(p), _) => self.tr(Msg::ToastAddedNeeds).replace("{name}", &spaced(self.partner_name(p))),
			(None, true) => self.tr(Msg::ToastAdded).to_string(),
			(None, false) => self.tr(Msg::ToastAddedOffline).to_string(),
		});
		self.toast_action = missing.map(|p| (self.tr(Msg::ToastOpenSetup).to_string(), Action::SelectPartner(p)));
	}

	/// 最初の画面の「これを始める」。
	pub fn start_first_purpose(&mut self) {
		let next = match self.first_choice {
			0 => {
				if self.add_recipe("chat-echo").is_none() {
					return;
				}
				Partner::Twitch
			}
			1 => {
				if self.add_recipe("assistant-output").is_none() || self.add_recipe("ai-hears-chat").is_none() || self.add_recipe("ai-hears-voice").is_none() {
					return;
				}
				Partner::Ai
			}
			_ => {
				// 報酬と身ぶりを選んでから入れる。
				self.can = RECIPES.iter().position(|r| r.id == "channel-point-avatar").map(Can::Recipe);
				self.apply(Action::SelectTab(Tab::Features));
				return;
			}
		};
		if self.api.online {
			self.apply(Action::ReloadEngine);
		} else {
			self.apply(Action::StartEngine);
		}
		self.apply(Action::SelectPartner(next));
		self.toast = Some(self.tr(Msg::ToastFirstReady).to_string());
	}

	fn run_flow_trial(&mut self, index: usize) {
		if let Some(node_id) = self.flow_infos.get(index).and_then(|info| info.reward_node.clone()) {
			self.run_trial(node_id, self.trial.clone());
		}
	}

	/// 選んだ報酬がなければ、仮の報酬が届いたことにする。
	pub fn run_trial(&mut self, node_id: String, mut draft: crate::recipes::TwitchTrialDraft) {
		if draft.reward_id.is_empty() {
			draft.reward_id = "trial-reward".into();
		}
		match build_trial_inputs(&draft, &node_id) {
			Ok(inputs) => {
				self.pinned_cause = None;
				let kind = if self.i18n.is_japanese() { draft.kind.label_ja() } else { draft.kind.label_en() };
				self.pending_cmds.push(BackendCmd::RunTwitchTrial {
					api_port: self.settings.api_port,
					instance_id: self.api.instance_id.clone(),
					graph_fq: String::new(),
					node_id,
					event_label: kind.to_string(),
					inputs,
				});
			}
			Err(reason) => self.toast = Some(reason),
		}
	}

	/// 3つの画面の操作。ここで扱わないものは `false`。
	pub fn apply_page(&mut self, action: Action) -> bool {
		if self.word_action(action) || self.mic_action(action) || self.past_action(action) || self.stage_action(action) || self.prep_action(action) || self.recap_action(action) {
			return true;
		}
		match action {
			Action::SelectPartner(partner) => {
				let entering = self.tab != Tab::Connect;
				if partner == Partner::Mic && self.api.online {
					self.load_mic();
				}
				if self.partner != Some(partner) {
					self.tab_scroll[Self::tab_index(Tab::Connect)] = 0.0;
					self.trial_history.clear();
					self.links.error = None;
				}
				self.partner = Some(partner);
				if entering {
					self.apply(Action::SelectTab(Tab::Connect));
				}
			}
			Action::SelectCan(can) => {
				self.can = Some(can);
				self.tab_scroll[Self::tab_index(Tab::Features)] = 0.0;
				self.trial_history.clear();
				self.apply(Action::SelectTab(Tab::Features));
			}
			Action::SelectPref(pref) => {
				self.pref = pref;
				self.load_past();
				self.tab_scroll[Self::tab_index(Tab::System)] = 0.0;
				self.apply(Action::SelectTab(Tab::System));
			}
			Action::RestartEngine => {
				self.links.waiting_restart = false;
				// 次に応答があるまでは「準備しています」。
				self.engine_running = true;
				self.api.online = false;
				self.pending_cmds.push(BackendCmd::RestartEngine);
			}
			Action::FillModerator => self.links.logins[1] = self.links.logins[0].clone(),
			Action::SaveTwitch => {
				if let Some(saved) = self.links.twitch.clone()
					&& self.twitch_problem().is_none()
				{
					let [broadcaster, moderator] = self.logins();
					self.links.saving = true;
					self.setup(SetupCmd::SaveTwitch { broadcaster, moderator, revision: saved.revision, source: saved.source });
				}
			}
			Action::RevertTwitch => {
				self.active_field = None;
				self.links.error = None;
				if let Some(saved) = &self.links.twitch {
					self.links.logins = [saved.broadcaster.clone(), saved.moderator.clone()];
				}
			}
			Action::Authorize(i) => {
				self.links.error = None;
				self.setup(SetupCmd::Authorize(i));
			}
			Action::SetService(i) => {
				if let (Some(draft), Some(saved)) = (&mut self.links.ai_draft, &self.links.ai) {
					draft.set_service(i, saved);
					self.links.own_models = OwnModels::Unasked;
				}
			}
			Action::SetModel(i) => {
				let model = self.links.models().get(i).map(|(id, _)| id.to_string());
				if let (Some(draft), Some(model)) = (&mut self.links.ai_draft, model) {
					draft.model = model;
				}
			}
			Action::AskModels => {
				if let Some(ask) = self.links.ai_draft.as_ref().and_then(AiDraft::ask)
					&& self.links.own_models != OwnModels::Asking
				{
					self.links.own_models = OwnModels::Asking;
					self.setup(SetupCmd::OwnModels(ask));
				}
			}
			Action::NoAiKey => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.key = KeyChoice::NoKey;
				}
			}
			Action::KeepModel => {}
			Action::UseEnvKey => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.key = KeyChoice::Environment;
				}
			}
			Action::KeepKey => {
				if let Some(draft) = &mut self.links.ai_draft
					&& draft.key == KeyChoice::ChatGpt
				{
					draft.key = KeyChoice::Keep;
				}
			}
			Action::UsePlan => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.key = KeyChoice::ChatGpt;
				}
				if self.links.plan_models.is_empty() && self.links.plan.state != PlanState::Waiting {
					self.setup(SetupCmd::ChatGpt(PlanAct::Check));
				}
			}
			Action::ChatGpt(act) => {
				self.links.error = None;
				self.setup(SetupCmd::ChatGpt(act));
			}
			Action::PasteKey => self.pending_clip = Some(ClipOp::TakeKey),
			Action::ToggleTrigger(i) => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.triggers[i] = !draft.triggers[i];
				}
			}
			Action::SetPolicy(i) => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.policy = i;
				}
			}
			Action::EditRole => self.edit_role(),
			Action::ToggleAiAvatar => {
				if let Some(draft) = &mut self.links.ai_draft {
					draft.avatar = !draft.avatar;
				}
			}
			Action::SaveAi => {
				if self.ai_problem().is_none()
					&& let (Some(saved), Some(draft)) = (&self.links.ai, &self.links.ai_draft)
				{
					let body = draft.body(saved);
					self.links.saving = true;
					self.editing_role = false;
					self.setup(SetupCmd::SaveAi(body));
				}
			}
			Action::RevertAi => self.revert_ai(),
			Action::StartApp(i) => {
				if let Some(app) = self.api.managed_apps.get(i).cloned() {
					self.move_app(app.id, app.label, AppMove::Open);
				}
			}
			Action::CloseApp(i, reopen) => {
				if let Some(app) = self.api.managed_apps.get(i).cloned() {
					self.move_app(app.id, app.label, if reopen { AppMove::Reopen } else { AppMove::Close });
				}
			}
			Action::CopyOutputUrl => self.pending_clip = Some(ClipOp::Copy(self.output_url())),
			Action::CopyApiUrl => self.pending_clip = Some(ClipOp::Copy(self.api_url())),
			Action::LoadRewards => {
				self.links.rewards = None;
				self.setup(SetupCmd::Rewards);
			}
			Action::ChooseReward(i) => {
				if let Some(Ok(rewards)) = &self.links.rewards
					&& let Some(reward) = rewards.get(i)
				{
					self.trial.reward_id = reward.id.clone();
					self.trial.reward_title = reward.title.clone();
					self.trial.cost = u32::try_from(reward.cost).unwrap_or(u32::MAX);
				}
			}
			Action::ChooseAnyReward => self.trial.reward_id.clear(),
			Action::ChooseGesture(i) => self.gesture = i,
			Action::AddRecipe => {
				if let Some(Can::Recipe(i)) = self.current_can()
					&& let Some(index) = self.add_recipe(RECIPES[i].id)
				{
					self.can = Some(Can::Flow(index));
					self.trial.kind = TwitchTrialKind::ChannelPoints;
					self.after_adding(RECIPES[i].requires);
				}
			}
			Action::RunFlowTrial(index) => self.run_flow_trial(index),
			// 取り込みは本体の仕事。はじめての人の本体は、まだ動いていない。
			Action::UseEarlier => {
				if !self.is_running() {
					self.apply(Action::StartEngine);
				}
				self.apply(Action::SelectPref(Pref::Profiles));
			}
			Action::ImportProfile => self.pending_import = self.links.importing != crate::setup::Importing::Busy,
			Action::ActivateProfile(i) => {
				if let Some(profile) = self.links.profiles.get(i).cloned() {
					if matches!(self.links.importing, crate::setup::Importing::Failed(_)) {
						self.links.importing = crate::setup::Importing::No;
					}
					self.setup(SetupCmd::Activate(profile.id));
				}
			}
			_ => return false,
		}
		true
	}
}

/// 欧文で終わる名前の後ろだけ、和文との間を空ける。
fn spaced(name: String) -> String {
	if name.ends_with(|c: char| c.is_ascii_alphanumeric()) { name + " " } else { name }
}

/// 報酬の構成へ、選んだ報酬・身ぶり・届け先を書き込む。注釈と並びは保つ。
fn reward_source(source: &str, reward_id: &str, intent: &str, base_key: &str) -> String {
	let quoted = |value: &str| toml_edit::Value::from(value).to_string().trim().to_string();
	source
		.lines()
		.map(|line| {
			if line.starts_with("properties.channel_points_reward_id") {
				format!("properties.channel_points_reward_id = {}", quoted(reward_id))
			} else if line.starts_with("properties.value = { intents") {
				format!("properties.value = {{ intents = [{intent}] }}")
			} else if line == format!("properties.value = {}", quoted(DEFAULT_BASE_KEY)) {
				format!("properties.value = {}", quoted(base_key))
			} else {
				line.to_string()
			}
		})
		.collect::<Vec<_>>()
		.join("\n")
		+ "\n"
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn old_transport_is_actionable_even_if_both_apps_are_running() {
		let mut s = AppState::preview_sample(Tab::Connect, crate::theme::ThemePreference::AnnularEclipse, "ja-JP");
		s.partner = None;
		s.api.local_motion = Some(false);
		assert_eq!(s.current_partner(), Partner::Motion);
		assert_eq!(s.partner_state(Partner::Motion).0, Dot::Need);
		assert_ne!(s.partners_answer().0, s.tr(Msg::PartnersGoodTitle));
		s.api.local_motion = Some(true);
		assert_eq!(s.partner_state(Partner::Motion).0, Dot::Good);
	}

	#[test]
	fn reward_choice_is_written_into_the_flow() {
		let recipe = RECIPES.iter().find(|r| r.id == "channel-point-avatar").unwrap();
		for gesture in &GESTURES {
			let text = reward_source(recipe.toml_source, "id-\"1\"", gesture.intent, "un-motion/frame/me");
			let doc: toml::Table = text.parse().expect("valid TOML");
			let nodes = doc["nodes"].as_array().unwrap();
			let of = |id: &str| nodes.iter().find(|n| n["id"].as_str() == Some(id)).unwrap()["properties"].clone();
			assert_eq!(of("reward")["channel_points_reward_id"].as_str(), Some("id-\"1\""));
			assert_eq!(of("avatar_key")["value"].as_str(), Some("un-motion/frame/me"));
			assert_eq!(of("gesture")["value"]["intents"].as_array().unwrap().len(), 1);
			assert!(text.starts_with('#'), "comments stay");
		}
	}

	#[test]
	fn a_flow_is_described_by_its_own_words_and_parts() {
		let recipe = RECIPES.iter().find(|r| r.id == "chat-echo").unwrap();
		let info = FlowInfo::read("a/b", recipe.toml_source);
		assert!(!info.title.is_empty() && !info.description.is_empty());
		assert_eq!(info.lanes, [Lane::Chat, Lane::Speech, Lane::Subtitle]);
		assert!(info.reward_node.is_none());
		let reward = RECIPES.iter().find(|r| r.id == "channel-point-avatar").unwrap();
		assert_eq!(FlowInfo::read("a/b", reward.toml_source).reward_node.as_deref(), Some("a/b::reward"));
	}
}
