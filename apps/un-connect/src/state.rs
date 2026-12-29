//! Complete UI state, settings persistence (`un-connect-ui.toml`), and Flowgraph Studio routing.

use crate::backend::{FlowReport, SaveError, ApiSnapshot, AppEvent, BackendCmd, LogLevel, ModeItem, LogLine, SuiteSnapshot};
use crate::flowgraph::{
	AddItem, Catalog, ELSEWHERE, FlowFileEntry, FlowMap, FlowProblem, LocalFlowDoc, PropRow, SceneNames, SceneOverlay, active_profile_info,
	bundled_catalog, can_connect, detect_profile_api_port, discover_flowgraphs, free_name, localize_catalog, search_nodes,
};
use crate::i18n::{I18n, Msg};
use crate::icons::BrandArt;
use crate::recipes::{
	PROFILE_TEMPLATES, SearchTarget, TrialMode, TrialOutcome, TwitchTrialDraft, TwitchTrialKind,
	recipe_place, search_features,
};
use crate::score::{self, Chain, Lane, Score};
pub use crate::view::{Can, Dot, FlowInfo, GESTURES, Partner, Pref};
use crate::mic::MicSetup;
use crate::history::{History, Past};
use crate::prep::{Home, PrepAct, PrepField, PrepView};
use crate::recap::{RecapAct, RecapView};
use crate::records::{Record, Seen};
use crate::stage::{Look, StageAct, StageView};
use crate::wiring::{self, Opened, Places};
use crate::words::Words;
use crate::setup::{AppMove, Links, SetupCmd};
use crate::theme::{AppKeyColor, ResolvedPalette, Richness, ThemePreference};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use unuit::Bounds;
use unuit_ui::{Editor, Field};
use unuit_flow::{FlowCommand, FlowController, FlowScene, PortSide, estimate_node_size};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
	Control,
	Prepare,
	Features,
	Flowgraph,
	Connect,
	Recap,
	System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFilter {
	/// 時刻つきの、できごとだけ。
	Notable,
	All,
	Warn,
	Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeOption {
	System,
	AnnularEclipse,
	MidnightSun,
	LunarEclipse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
	NodeProp(usize),
	FlowTitle,
	/// Twitch のログイン名。0 = 配信者、1 = 投稿用。
	Login(usize),
	AiName,
	/// 自分の AI サーバーのアドレス。
	AiServer,
	TrialName,
	TrialViewers,
	TrialRewardTitle,
	TrialMessage,
	TrialTtsText,
	NewProfileLabel,
	WordSurface,
	WordReading,
	Prep(PrepField),
	/// 記録の中を探す言葉。
	LogSearch,
	/// 配信に重ねる画面の色。0 は全体、1 からは話し手(コメント、マイク、AI)。
	StageColor(usize),
}

/// 窓の持ち主だけが触れる、クリップボードへの頼み事。
#[derive(Clone, Debug)]
pub enum ClipOp {
	Copy(String),
	/// 貼り付けた文字を AI の鍵として受け取る。
	TakeKey,
}

/// 保存していない変更を片付けた後に、することがら。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
	Graph(usize),
	/// 新しいフロー。`true` なら、いまの配線を写す。
	Draft(bool),
	/// アプリを終える。
	Exit,
	/// 窓の「×」。動いている間は、隠して続ける事もできる。
	Close,
	/// UNPM の「閉じて更新」。前から動いていた本体も止めて、ファイルを空ける。
	Update,
}

/// 進む前にたずねること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
	Leave(Next),
	/// 開いた後に、ほかで変えられていた。
	Changed,
	/// 動いている間に、窓を閉じようとした。
	Close,
	/// 配信か録画の途中に、更新のために閉じるよう頼まれた。
	Update,
	/// 開いている配線を消す。
	Remove,
}

#[derive(Clone, Debug)]
pub struct PinDropContext {
	pub from_node: String,
	pub from_port: String,
	pub from_side: PortSide,
	pub from_type: String,
	pub drop_world: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	SelectTab(Tab),
	SelectPartner(Partner),
	SelectCan(Can),
	SelectPref(Pref),
	RestartEngine,
	FillModerator,
	SaveTwitch,
	RevertTwitch,
	Authorize(usize),
	SetService(usize),
	/// 自分のサーバーへ、モデルの一覧を尋ねる。
	AskModels,
	NoAiKey,
	SetModel(usize),
	/// 一覧にないモデルを使い続ける。
	KeepModel,
	UseEnvKey,
	/// 保存済みの鍵のまま使う。
	KeepKey,
	/// 鍵の代わりに、ChatGPT のプランを使う。
	UsePlan,
	ChatGpt(crate::setup::PlanAct),
	PasteKey,
	ToggleTrigger(usize),
	SetPolicy(usize),
	EditRole,
	ToggleAiAvatar,
	SaveAi,
	RevertAi,
	StartApp(usize),
	/// アプリに閉じるよう頼む。`true` なら、閉じた後に開き直す。
	CloseApp(usize, bool),
	/// 窓を閉じた時にすること。
	SetOnClose(usize),
	CopyOutputUrl,
	Stage(StageAct),
	Prep(PrepAct),
	Recap(RecapAct),
	CopyApiUrl,
	LoadRewards,
	ChooseReward(usize),
	ChooseAnyReward,
	ChooseGesture(usize),
	AddRecipe,
	RunFlowTrial(usize),
	ActivateProfile(usize),
	/// 最初の画面から、以前の設定の取り込みへ進む。
	UseEarlier,
	/// 以前の設定ファイルを選ぶ窓を開く。
	ImportProfile,
	ToggleFlowList,
	OpenFlowInStudio(usize),
	/// 譜面の出来事を1つ選ぶ。
	SelectChain(u64),
	ApplyRemedy,
	TryReward,
	TrySpeech,
	/// 声で話しかける配線を入れる。
	SetupMic,
	/// 控えの内容へ戻す。
	RestorePast(usize),
	/// 同じマイクで、聞き取りを始め直す。
	RetryMic,
	/// 使うマイク。0 はこの PC の既定、あとは並び順。
	UseMic(usize),
	/// 読み方をすぐ足す。
	OpenWords,
	SaveWord,
	ClearWord,
	PickWord(usize),
	RemoveWord(usize),
	RestoreWord,
	TryWord,
	/// 前の読みへ戻す。
	BackWord(usize),
	/// 「配信」の出来事から、読みを直す。
	FixReading,
	StopFixing,
	FixWord(usize),
	ConnectWords,
	ChooseFirst(usize),
	StartFirst,
	StartEngine,
	StopEngine,
	TogglePause,
	ToggleVoiceMute,
	ReloadEngine,
	LaunchSuite,
	LaunchSuiteApp(usize),
	SelectGraph(usize),
	DismissToast,
	SaveGraph,
	NewGraph,
	CopyGraph,
	RemoveGraph,
	UndoGraph,
	RedoGraph,
	FocusSelection,
	/// 畳んだノードと、使っていない接点も出す。
	ToggleFlowDetail,
	RemoveSelectedNode,
	ToggleGridSnap,
	ToggleWireRouting,
	GroupSelected,
	TriggerSelectedNode,
	OpenQuickAdd,
	CloseQuickAdd,
	QuickAddInsert(usize),
	OpenCmdPalette,
	CloseCmdPalette,
	CmdPaletteSelect(usize),
	SelectTrialKind(TwitchTrialKind),
	RunPreflightSubtitle,
	SelectProfileTemplate(usize),
	CreateProfileFromTemplate,
	EditProp(usize),
	NextPropValue(usize),
	/// たずねた画面への答え。0 が勧める答え、2 は「やめる」、3 は「次からもこうする」の入切。
	Answer(usize),
	ShowProblem(usize),
	SetTheme(ThemeOption),
	ToggleStage,
	SetLocale(usize),
	ToggleTray,
	ToggleAutoStart,
	FocusField(FieldId),
	SetLogFilter(LogFilter),
	ClearLogs,
	ExportLogs,
	OpenProfileFolder,
	CheckUpdates,
}

/// 最初の画面で選ぶ目的と、入れるレシピ。
pub const FIRST_PURPOSES: [&str; 3] = ["chat-echo", "assistant-output", "channel-point-avatar"];

/// 止まっている段を直すために、いま実際にできる一手。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remedy {
	StartApp(String, String),
	TestSpeech,
	CheckLinks,
	/// 止まった配線の実行を、読み直して動かす。
	Reload,
	/// 読み込めない配線を開いて、理由を見せる。
	OpenWiring,
}

/// 窓を閉じた時にすること。並びは設定の選択肢と同じ。
pub const ON_CLOSE: [&str; 3] = ["ask", "stop", "hide"];

fn default_richness() -> String {
	"un-rich".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
	pub stage_symbols: bool,
	pub theme_mode: String,
	#[serde(default = "default_richness")]
	pub ui_richness: String,
	pub language: String,
	pub api_port: u16,
	pub system_tray_enabled: bool,
	pub auto_start_engine: bool,
	/// 動いている間に窓を閉じた時。`ON_CLOSE` のどれか。
	pub on_close: String,
	#[serde(default)]
	pub window_x: Option<i32>,
	#[serde(default)]
	pub window_y: Option<i32>,
	#[serde(default)]
	pub window_w: Option<u32>,
	#[serde(default)]
	pub window_h: Option<u32>,
}

impl Default for UiSettings {
	fn default() -> Self {
		Self {
			stage_symbols: false,
			theme_mode: "system".into(),
			ui_richness: default_richness(),
			language: "system".into(),
			api_port: 57000,
			system_tray_enabled: true,
			auto_start_engine: false,
			on_close: ON_CLOSE[0].into(),
			window_x: None,
			window_y: None,
			window_w: None,
			window_h: None,
		}
	}
}

impl UiSettings {
	pub fn config_path() -> Option<PathBuf> {
		let appdata = std::env::var_os("APPDATA").map(PathBuf::from)?;
		Some(appdata.join("UN Virtual Avatar Connect").join("un-connect-ui.toml"))
	}

	pub fn load() -> Self {
		let Some(path) = Self::config_path() else {
			return Self::default();
		};
		std::fs::read_to_string(&path)
			.ok()
			.and_then(|raw| toml::from_str(&raw).ok())
			.unwrap_or_default()
	}

	pub fn save(&self) {
		let Some(path) = Self::config_path() else { return };
		if let Some(parent) = path.parent() {
			let _ = std::fs::create_dir_all(parent);
		}
		if let Ok(raw) = toml::to_string_pretty(self) {
			let _ = std::fs::write(path, raw);
		}
	}
}

pub struct AppState {
	pub version: &'static str,
	pub tab: Tab,
	/// 選んだ項目。選んでいなければ、画面が最初に見せるべきものを決める。
	pub partner: Option<Partner>,
	pub can: Option<Can>,
	pub pref: Pref,
	pub links: Links,
	pub words: Words,
	pub past: History,
	pub stage: StageView,
	pub prep: PrepView,
	pub recap: RecapView,
	pub mic: Option<MicSetup>,
	pub mic_error: Option<String>,
	pub gesture: usize,
	/// AI の役割を外の編集アプリで書いている。
	pub editing_role: bool,
	pub flow_list_open: bool,
	pub list_scrolls: [f32; 7],
	pub pending_setup: Vec<SetupCmd>,
	pub pending_clip: Option<ClipOp>,
	pub settings: UiSettings,
	pub theme_pref: ThemePreference,
	pub richness: Richness,
	pub os_dark: Option<bool>,
	pub has_ja_font: bool,
	pub i18n: I18n,
	pub cast: Vec<crate::portraits::Actor>,
	pub brand: Option<BrandArt>,
	pub preview_mode: bool,
	pub catalog_mode: bool,
	pub guard_blocked: Option<String>,

	pub engine_running: bool,
	pub engine_pid: Option<u32>,
	pub api: ApiSnapshot,
	pub suite: SuiteSnapshot,
	pub modes_list: Vec<ModeItem>,
	pub score: Score,
	/// 選んで固定した出来事。`None` なら最新を見せる。
	pub pinned_cause: Option<u64>,
	pub configured_lanes: Vec<Lane>,
	/// 段ごとの、最初に見つかったノード（完全名）。試し打ちに使う。
	pub entry_nodes: HashMap<Lane, String>,
	pub first_choice: usize,
	pub sample_first: bool,
	pub focused: Option<Action>,

	pub profile_id: String,
	pub profile_dir: Option<PathBuf>,
	pub flow_root: Option<PathBuf>,
	pub flow_files: Vec<FlowFileEntry>,
	/// `flow_files` と同じ並び。
	pub flow_infos: Vec<FlowInfo>,
	/// 配線どうしの線。
	pub flow_map: Arc<FlowMap>,
	/// 一覧にない配線（まだ保存していない物）を開いている間は、どれも指さない。
	pub selected_graph: usize,
	pub active_doc: Option<LocalFlowDoc>,
	pub catalog: Catalog,
	/// 最後の保存や読み直しで、本体が受け付けなかった理由。
	pub rejected: Vec<FlowProblem>,
	pub saving_flow: bool,
	/// 選んだ配線を、ファイルとして読めない理由。
	pub unreadable: Option<FlowProblem>,
	pub ask: Option<Ask>,
	leaving: Option<Next>,
	/// 窓を閉じてよい。
	pub exit_now: bool,
	/// 「止めて閉じる」を選んだ。始め直して別に動いている本体も止める。
	pub stop_all: bool,
	/// 窓だけを隠し、動き続ける。
	pub hide_now: bool,
	/// 閉じ方を、次からもたずねない。
	pub remember_close: bool,
	pub node_pulses: HashMap<String, f32>,
	/// 書いてある配線の、全部のノードと接点。
	pub flow_full: FlowScene,
	/// 画面に出す図。当たり判定もこれで行う。
	pub flow_scene: FlowScene,
	/// 畳んだノードと、それを見せているノード。
	pub flow_folded: BTreeMap<String, String>,
	pub flow_look: wiring::Look,
	flow_opened: Opened,
	/// 読みやすく並べ直した場所。保存するファイルには、人が動かすまで書かない。
	flow_places: Option<Places>,
	pub flow_ctrl: FlowController,
	pub pending_fit: bool,
	pub last_canvas_rect: Option<Bounds>,

	pub records: Vec<Record>,
	pub seen: Seen,
	pub logs: Vec<LogLine>,
	pub log_filter: LogFilter,
	pub unpm_status: Option<(String, bool)>,
	pub toast: Option<String>,
	/// 出したお知らせと、その時刻。読み終える頃に自分で消える。
	toast_seen: Option<(String, std::time::Instant)>,
	pub toast_action: Option<(String, Action)>,

	pub hovered: Option<Action>,
	pub pressed: Option<Action>,
	pub tab_scroll: [f32; 7],
	pub active_field: Option<(FieldId, Field)>,
	pub editing_prop: Option<(String, String)>,
	pub quick_add_open: bool,
	pub quick_add_selected: usize,
	pub quick_add_field: Option<Field>,
	pub quick_add_pin_ctx: Option<PinDropContext>,
	pub cmd_palette_open: bool,
	pub cmd_palette_selected: usize,
	/// 機能ではなく、いま開いている配線の中を探している。
	pub cmd_palette_here: bool,
	pub log_search: String,
	pub cmd_palette_field: Option<Field>,
	pub trial: TwitchTrialDraft,
	pub trial_tts_text: String,
	pub trial_history: Vec<TrialOutcome>,
	pub selected_template: usize,
	pub new_profile_label: String,
	pub pending_cmds: Vec<BackendCmd>,
	pub pending_export_logs: bool,
	pub pending_import: bool,
}

/// 本体が配線の置き場所を見分ける名前。
fn root_identity(root: Option<&Path>) -> Option<String> {
	Some(root?.canonicalize().ok()?.to_string_lossy().replace('\\', "/"))
}

/// 検索欄で探す言葉。変換中の読みでは、まだ探さない。
fn search_word(field: &Option<Field>) -> &str {
	field.as_ref().map_or("", Field::value)
}

pub fn new_field(text: &str) -> Option<Field> {
	Editor::new(text.to_string()).ok().map(|ed| Field::new(ed, 96))
}

impl AppState {
	pub fn new(has_ja_font: bool) -> Self {
		Self::with_settings(has_ja_font, UiSettings::load())
	}

	fn with_settings(has_ja_font: bool, mut settings: UiSettings) -> Self {
		let theme_pref = ThemePreference::from_stored(Some(&settings.theme_mode));
		let richness = Richness::from_key(settings.ui_richness.trim()).unwrap_or(Richness::UnRich);
		let i18n = I18n::new(&settings.language, has_ja_font);
		let mut catalog = bundled_catalog();
		localize_catalog(&mut catalog, i18n.is_japanese());
		let (profile_id, profile_dir) = active_profile_info();
		// 番号は本体の設定が決める。古い保存値が残っていても、いまのプロファイルに従う。
		if let Some(port) = detect_profile_api_port(profile_dir.as_deref()) {
			settings.api_port = port;
		}
		let (flow_root, flow_files) = discover_flowgraphs();
		let mut st = Self {
			version: APP_VERSION,
			tab: Tab::Control,
			partner: None,
			can: None,
			pref: Pref::Look,
			links: Links::default(),
			words: Words::default(),
			past: History::default(),
			stage: StageView::default(),
			prep: PrepView::default(),
			recap: RecapView::default(),
			mic: None,
			mic_error: None,
			gesture: 0,
			editing_role: false,
			flow_list_open: false,
			list_scrolls: [0.0; 7],
			pending_setup: Vec::new(),
			pending_clip: None,
			settings,
			theme_pref,
			richness,
			os_dark: Some(true),
			has_ja_font,
			i18n,
			cast: Vec::new(),
			brand: BrandArt::load(),
			preview_mode: false,
			catalog_mode: false,
			guard_blocked: None,
			engine_running: false,
			engine_pid: None,
			api: ApiSnapshot {
				online: false,
				paused: false,
				has_ai: false,
				active_mode: String::new(),
				modes: Vec::new(),
				managed_apps: Vec::new(),
				issues: Vec::new(),
				diagnostics_count: 0,
				local_motion: None,
				instance_id: "default".into(),
				runtime_trace_nodes: Vec::new(),
				inactive_exec_nodes: std::collections::HashSet::new(),
				problems: Vec::new(),
				voice_muted: false,
				voice_worker_count: 0,
				voice_failed: false,
				bos_count: 0,
				vmc_routes: 0,
				recording: false,
				live: false,
				known: false,
			},
			suite: SuiteSnapshot::default(),
			modes_list: Vec::new(),
			score: Score::default(),
			pinned_cause: None,
			configured_lanes: Vec::new(),
			entry_nodes: HashMap::new(),
			first_choice: 0,
			sample_first: false,
			focused: None,
			profile_id,
			profile_dir,
			flow_root,
			flow_files,
			flow_infos: Vec::new(),
			flow_map: Arc::default(),
			selected_graph: 0,
			active_doc: None,
			catalog,
			rejected: Vec::new(),
			saving_flow: false,
			unreadable: None,
			ask: None,
			leaving: None,
			exit_now: false,
			stop_all: false,
			hide_now: false,
			remember_close: false,
			node_pulses: HashMap::new(),
			flow_full: FlowScene::default(),
			flow_scene: FlowScene::default(),
			flow_folded: BTreeMap::new(),
			flow_look: wiring::Look::default(),
			flow_opened: Opened::default(),
			flow_places: None,
			flow_ctrl: {
				let mut ctrl = FlowController::new();
				ctrl.minimap_visible = false;
				ctrl
			},
			pending_fit: true,
			last_canvas_rect: None,
			logs: vec![LogLine {
				level: LogLevel::Info,
				text: format!("U.N. Connect {APP_VERSION} initialized."),
			}],
			records: crate::records::load(),
			seen: Seen::default(),
			log_filter: LogFilter::Notable,
			unpm_status: None,
			toast: None,
			toast_seen: None,
			toast_action: None,
			hovered: None,
			pressed: None,
			tab_scroll: [0.0; 7],
			active_field: None,
			editing_prop: None,
			quick_add_open: false,
			quick_add_selected: 0,
			quick_add_field: None,
			quick_add_pin_ctx: None,
			cmd_palette_open: false,
			cmd_palette_selected: 0,
			cmd_palette_here: false,
			log_search: String::new(),
			cmd_palette_field: None,
			trial: TwitchTrialDraft::default(),
			trial_tts_text: "こんにちは。聞こえますか。".into(),
			trial_history: Vec::new(),
			selected_template: 0,
			new_profile_label: String::new(),
			pending_cmds: Vec::new(),
			pending_export_logs: false,
			pending_import: false,
		};
		if !st.flow_files.is_empty() {
			st.load_graph(0, false);
		}
		st.refresh_flows();
		st.stored_preps();
		st
	}

	pub fn preview_sample(tab: Tab, theme_pref: ThemePreference, locale: &str) -> Self {
		Self::preview_sample_with_richness(tab, theme_pref, locale, Richness::UnRich)
	}

	pub fn preview_sample_with_richness(tab: Tab, theme_pref: ThemePreference, locale: &str, richness: Richness) -> Self {
		let mut st = Self::with_settings(true, UiSettings { language: locale.into(), ..UiSettings::load() });
		st.tab = tab;
		st.theme_pref = theme_pref;
		st.richness = richness;
		st.settings.ui_richness = richness.key().to_string();
		st.preview_mode = true;
		st.engine_running = true;
		st.engine_pid = Some(18420);
		st.api.online = true;
		st.api.active_mode = "streaming".into();
		st.modes_list = [("streaming", "配信本番"), ("daily", "ふだん")]
			.map(|(id, label)| ModeItem { id: id.into(), label: label.into() })
			.to_vec();
		st.score.ingest(&score::sample_rows(SAMPLE_NOW, false));
		st.api.bos_count = 3;
		st.api.has_ai = true;
		st.api.vmc_routes = 1;
		st.api.voice_worker_count = 1;
		st.settings.api_port = 57000;
		st.suite.motion.running = true;
		st.api.local_motion = Some(true);
		st.suite.motion.detail = "Motion running".into();
		st.suite.avatar.running = true;
		st.suite.avatar.detail = "Spout2 · 60 fps".into();
		st.suite.connect.running = true;
		st.suite.connect.detail = format!("Control API :{}", st.settings.api_port);
		st.suite.vet.running = false;
		st.suite.vet.detail = "Driving Cockpit".into();
		st.suite.obs.running = true;
		st.suite.obs.detail = "Browser Source".into();
		st.sample_setup();
		st.sample_records();
		st.logs = vec![
			LogLine { level: LogLevel::Info, text: format!("Control API listening on http://127.0.0.1:{}/api/v1/control", st.settings.api_port) },
			LogLine { level: LogLevel::Info, text: "Loaded active profile Flowgraphs via toml_edit".into() },
			LogLine { level: LogLevel::Info, text: "Motion and Avatar running".into() },
			LogLine { level: LogLevel::Warn, text: "TTS fallback voice armed (primary online)".into() },
		];
		st.unpm_status = Some(("UNPM 1.0.1 · package-schema = 2 ready".into(), false));
		// Prefer a rich real graph for the Studio preview shots (read-only).
		if let Some(idx) = st.flow_files.iter().position(|f| f.fq.contains("channel-points") || f.fq.contains("twitch-to-tts") || f.fq.contains("event-notices")) {
			st.load_graph(idx, false);
		}
		if let Some(n) = st.flow_scene.nodes.first() {
			st.flow_ctrl.select_nodes([n.id.clone()]);
		}
		st.refresh_flows();
		st
	}

	/// 画面見本のつなぐ相手。本物と同じ形の応答を取り込む。
	fn sample_setup(&mut self) {
		use crate::setup::{AiSetup, Profile, Reward, SetupEvent as E, TwitchSetup};
		// 配信ログには役割を、ログイン欄には見本と分かるアカウント名を使う。
		let broadcaster = if self.tab == Tab::Control { self.tr(Msg::TwitchBroadcaster) } else { "demo_streamer" };
		let twitch = TwitchSetup { broadcaster: broadcaster.into(), moderator: "demo_bot".into(), revision: "1".into(), ..TwitchSetup::default() };
		let partner = match (self.tab, self.i18n.is_japanese()) {
			(Tab::Control, _) => self.tr(Msg::SceneAi),
			(_, true) => "共演者",
			(_, false) => "Co-host",
		};
		let ai = serde_json::json!({
			"configured": true, "enabled": true, "persona_id": "cohost", "display_name": partner, "model": "gemini-4-neon",
			"credential_source": "environment", "observe_triggers": ["user", "twitch.chat"], "response_policy": "conversation",
			"custom_instructions": "配信の共演者として、配信者と視聴者に寄り添う。質問には短く答え、必要な時だけ話しかける。",
			"avatar_actions": true, "avatar_publish": true,
		});
		let rewards = [("1", "AIに質問", 300), ("2", "ズーム", 100), ("3", "水を飲む", 50)];
		let profiles = [("main", "いつもの配信", true), ("game", "ゲーム大会用", false)];
		for event in [
			E::Twitch(twitch),
			E::Authorized(0, true, None),
			E::Authorized(1, true, None),
			E::Ai(Box::new(AiSetup { raw: ai })),
			E::Rewards(Ok(rewards.map(|(id, title, cost)| Reward { id: id.into(), title: title.into(), cost }).into())),
			E::Profiles(profiles.map(|(id, label, active)| Profile { id: id.into(), label: label.into(), active }).into()),
		] {
			self.setup_event(event);
		}
	}

	fn sample_records(&mut self) {
		let base = 1_798_330_000_000;
		let rows = [
			(0, false, "動き始めました"),
			(41, false, "COEIROINK v2を開きました"),
			(55, false, "プリセット「ゲーム配信」を適用しました"),
			(310, false, "配信か録画が始まりました"),
			(2890, true, "読み上げが動いていません"),
			(2952, false, "COEIROINK v2を開き直しました"),
			(2976, false, "読み上げが直りました"),
			(7420, false, "プリセット「雑談」を適用しました"),
			(10960, false, "配信か録画が終わりました"),
			(11015, false, "片付けました"),
		];
		self.records = rows.map(|(sec, bad, text)| Record { at_ms: base + sec * 1000, bad, text: text.into() }).into();
	}

	/// 止まっている段の相手を開く。
	fn fix_link(&mut self) {
		let partner = self.faulty_lanes().first().map(|lane| match lane {
			Lane::Ai => Partner::Ai,
			Lane::Speech => Partner::Speech,
			Lane::Voice => Partner::Mic,
			Lane::Avatar | Lane::Camera => Partner::Avatar,
			Lane::Subtitle | Lane::Obs | Lane::Game => Partner::Obs,
			_ => Partner::Twitch,
		});
		self.apply(partner.map_or(Action::SelectTab(Tab::Connect), Action::SelectPartner));
	}

	/// 画面見本の状態を切り替える。0 = 読み上げの故障、1 = 停止中、2 = まだ何も届かない、3 = 初めて。
	pub fn show_sample_case(&mut self, case: u8) {
		self.score.clear();
		match case {
			0 => {
				self.score.ingest(&score::sample_rows(SAMPLE_NOW, true));
				self.api.managed_apps = vec![crate::backend::ManagedApp { id: "coeiroink".into(), label: "COEIROINK".into(), running: false }];
			}
			1 => (self.engine_running, self.api.online) = (false, false),
			// 配信の前、後、始める前
			19..=21 => {
				self.sample_prep(false);
				self.sample_recap();
				(self.api.known, self.prep.ended) = (true, case == 20);
				self.prep.home = (case == 19).then_some(Home::Plan);
				if case == 20 {
					self.sample_tidy();
				}
				if case == 21 {
					(self.engine_running, self.api.online) = (false, false);
				}
			}
			// 動いている間に閉じる
			22 => self.ask = Some(Ask::Close),
			3 => self.sample_first = true,
			// 前の内容へ戻す
			10 => {
				self.pref = Pref::History;
				let past = |flow: Option<&str>, minutes: i64, nodes_now: Option<u64>, nodes_then: u64| Past {
					flow: flow.map(str::to_string),
					backup: String::new(),
					saved_at_ms: 1_798_290_000_000 - minutes * 60_000,
					nodes_now,
					nodes_then,
				};
				let chat = Some("features/chat-echo/main");
				self.past.list = Some(vec![
					past(chat, 0, Some(9), 8),
					past(chat, 26, Some(9), 6),
					past(None, 95, None, 0),
					past(Some("features/channel-point-avatar/main"), 1510, None, 5),
				]);
			}
			// OBS に重ねる画面
			11 => {
				self.partner = Some(Partner::Obs);
				self.stage = StageView { look: Some(Look::sample()), watched: true, ..StageView::default() };
			}
			// OBS のソースの大きさが、初期値のまま
			15 => {
				self.show_sample_case(11);
				self.stage.default_size = true;
			}
			// 自作のページを配信に出している
			17 => {
				self.show_sample_case(11);
				self.stage.own = crate::stage::Own { page: "sapporo".into(), alerts: true, effects: true, subtitles: false };
				let page = |name: &str| crate::stage::PageInfo { name: name.into(), ..Default::default() };
				self.stage.pages = vec![page("my-page"), crate::stage::PageInfo { live: true, changed: true, ..page("sapporo") }];
			}
			// 字幕を右下に寄せ、話し手ごとに色を分けた
			18 => {
				self.show_sample_case(11);
				let acts = [StageAct::Style(2), StageAct::LinesPlace(5), StageAct::LinesBack(1), StageAct::Voice(0, 4), StageAct::Voice(2, 3)];
				self.stage.look = acts.into_iter().try_fold(Look::sample(), |look, act| look.with(act));
			}
			// 決めた名前と違うアカウントでログインしている
			16 => {
				self.partner = Some(Partner::Twitch);
				self.links.authorized[1] = Some(false);
				self.links.others[1] = Some("previous_bot".into());
			}
			// 配信の支度と、報酬
			12 | 13 => self.sample_prep(case == 13),
			// 配信の振り返り
			23 | 24 => {
				use crate::setup::SetupEvent as E;
				use crate::words::{Word, WordBook, WordEvent};
				let words = [("神回", "かみかい", None), ("UN-01", "ユーエヌゼロワン", Some("うんぜろいち")), ("柱", "はしら", None)];
				let words = words.map(|(surface, reading, before)| Word {
					surface: surface.into(),
					reading: reading.into(),
					before: before.map(str::to_string),
					locked: false,
					pattern: false,
					rows: Vec::new(),
				});
				self.setup_event(E::Words(WordEvent::Book(WordBook { key: Some("reading".into()), unconnected: 0, words: words.into() })));
				self.entry_nodes.insert(Lane::Speech, "ai::speak".into());
				self.score.ingest(&score::sample_rows(SAMPLE_NOW, false));
				if case == 23 {
					self.apply(Action::FixReading);
					self.apply(Action::FixWord(2));
				} else {
					self.partner = Some(Partner::Speech);
					self.apply(Action::PickWord(1));
					self.commit_active_field();
				}
			}
			25 | 26 => {
				let source = "[meta]\ntitle = \"チャットを読み上げる\"\n\n[[nodes]]\nid = \"chat\"\nfeature = \"flowgraph.ingress.twitch\"\nposition = [60, 120]\n\n[[nodes]]\nid = \"speak\"\nfeature = \"flowgraph.tts.speak\"\nposition = [460, 120]\n\n[[edges]]\nfrom = \"chat:exec_out\"\nto = \"speak:exec_in\"\n\n[[edges]]\nfrom = \"chat:content\"\nto = \"speak:text\"\n";
				let (title, source) = if case == 25 { ("新しいフロー", None) } else { ("チャットを読み上げる（コピー）", Some(source)) };
				if let Ok(doc) = LocalFlowDoc::draft("own/flow-2".into(), PathBuf::new(), title, source) {
					self.show_doc(doc, usize::MAX, false);
					self.flow_ctrl.fit_scene(unuit::area(0.0, 0.0, 1080.0, 700.0), &self.flow_scene);
				}
			}
			// 自分の AI サーバー。モデルを選んだ後と、つながらなかった時
			33 => {
				self.show_sample_case(27);
				self.find_here();
				self.cmd_palette_field = new_field("twitch");
			}
			34 => {
				self.pref = Pref::Records;
				self.sample_records();
				self.log_search = "読み上げ".into();
				self.apply(Action::FocusField(FieldId::LogSearch));
			}
			30..=32 => {
				use crate::setup::{Imported, Importing};
				self.pref = Pref::Profiles;
				let done = Imported { id: "game".into(), label: "ゲーム大会用".into(), ..Default::default() };
				self.links.importing = Importing::Done(match case {
					30 => Imported { left_out: vec!["../bgm/list.txt".into()], keys_left: true, ..done },
					31 => Imported { converted: Some((6, 9)), ..done },
					_ => return self.links.importing = Importing::Failed("U.N. Connect の設定ファイルではないようです".into()),
				});
			}
			28 | 29 => {
				use crate::setup::{OWN, OwnModels};
				self.partner = Some(Partner::Ai);
				self.apply(Action::SetService(OWN));
				if let Some(draft) = &mut self.links.ai_draft {
					draft.set_server("http://127.0.0.1:8080/v1");
					if case == 28 {
						draft.model = "gemma-4-31b".into();
					}
				}
				self.links.own_models = if case == 28 {
					OwnModels::Ready(["gemma-4-31b", "gpt-oss-120b", "qwen3.5-9b", "qwen3.5-35b"].map(str::to_string).into())
				} else {
					OwnModels::Failed("no_answer".into())
				};
			}
			27 => {
				let main = include_str!("../../../flowgraph.example/chat-echo/main.flowgraph.toml");
				let tts = include_str!("../../../flowgraph.example/chat-echo/tts.flowgraph.toml");
				let flows = [("chat-echo/main", "コメントを受け取る", main), ("chat-echo/tts", "声で読み上げる", tts)];
				self.flow_map = crate::flowgraph::sketch(&flows.map(|(a, b, c)| (a.into(), b.into(), c.into()))).into();
				if let Ok(mut doc) = LocalFlowDoc::parse("chat-echo/main", PathBuf::new(), main) {
					doc.set_title("コメントを受け取る");
					let text = doc.render_toml();
					doc.mark_saved(text);
					self.show_doc(doc, usize::MAX, false);
					self.flow_ctrl.fit_scene(unuit::area(0.0, 0.0, 1080.0, 700.0), &self.flow_scene);
					self.flow_ctrl.select_nodes(["./tts::speaker".to_string()]);
				}
			}
			// ChatGPT のプランで使う AI。ログイン前・使用中・枠切れ
			35..=37 => {
				use crate::setup::{Plan, PlanState};
				self.partner = Some(Partner::Ai);
				self.links.plan.state = PlanState::SignedOut;
				self.apply(Action::UsePlan);
				if case == 35 {
					return;
				}
				self.links.plan = Plan { state: PlanState::Ready, account: Some("us…@example.com".into()), error: None };
				let models = [("gpt-6-luna", "GPT-6 Luna"), ("gpt-6.1-terra", "GPT-6.1 Terra"), ("gpt-6.2-sol", "GPT-6.2 Sol")];
				self.links.plan_models = models.map(|(id, name)| (id.into(), name.into())).into();
				if case == 37 {
					self.api.issues = vec![crate::backend::EngineIssue { component: "ai_reaction".into(), code: "plan_limit".into(), impact: String::new() }];
				}
			}
			14 => self.sample_recap(),
			// 認可の途中
			4 => {
				self.partner = Some(Partner::Twitch);
				self.links.authorized[1] = Some(false);
				self.links.sessions[1] = Some(crate::setup::AuthSession { pending: true, code: "HKQW-TRSM".into(), error: None });
			}
			// 読み方の辞書
			7 => {
				self.partner = Some(Partner::Speech);
				self.entry_nodes.insert(Lane::Speech, "main::speak".into());
				self.words.surface = "UNA".into();
				self.words.reading = "ゆーえぬ アバター".into();
				let words = [("初見", "しょけん"), ("草", "わら"), ("ROM専", "ろむせん"), ("UNARIN", "うなりん"), ("VRM", "ぶいあーるえむ")];
				let words = words.map(|(surface, reading)| crate::words::Word { surface: surface.into(), reading: reading.into(), locked: false, pattern: false, before: None, rows: vec![serde_json::Value::Null ]});
				self.words.book = Some(crate::words::WordBook { key: Some("reading".into()), unconnected: 0, words: words.into() });
			}
			// マイクを選んだ後と、用意の途中
			8 | 9 => {
				self.partner = Some(Partner::Mic);
				self.configured_lanes.push(Lane::Voice);
				let stage = if case == 8 { crate::mic::MicStage::Listening } else { crate::mic::MicStage::Downloading(17_400_000, Some(49_704_573)) };
				let devices = ["マイク (USB Audio)", "マイク配列 (内蔵)"].map(str::to_string).into();
				self.mic = Some(MicSetup { devices, source: if case == 8 { "マイク (USB Audio)".into() } else { String::new() }, stage });
				if case == 8 {
					self.score.heard = "今日は何をして遊ぼうか".into();
				}
			}
			// 保存していない変更
			5 => {
				self.partner = Some(Partner::Ai);
				self.apply(Action::SetService(2));
			}
			6 => {
				self.show_sample_case(0);
				self.partner = Some(Partner::Speech);
			}
			_ => {}
		}
	}

	pub fn filtered_quick_add(&self) -> Vec<AddItem> {
		let pin = self.quick_add_pin_ctx.as_ref().map(|c| (c.from_type.as_str(), c.from_side));
		search_nodes(&self.catalog, search_word(&self.quick_add_field), pin)
	}

	/// ノードの名前を、いまの言語に合わせる。
	fn relabel(&mut self) {
		localize_catalog(&mut self.catalog, self.i18n.is_japanese());
		self.rebuild_flow_scene(false);
	}

	/// その入口に、線が1本しか入らないか。
	fn single_input(&self, node: &str, port: &str) -> bool {
		let feature = self.active_doc.as_ref().and_then(|d| d.node_feature(node));
		let entry = feature.and_then(|f| self.catalog.get(&f));
		entry.and_then(|e| e.inputs.iter().find(|p| p.name == port)).is_some_and(|p| !p.multi && !p.is_exec)
	}

	pub fn open_quick_add(&mut self) {
		self.commit_active_field();
		self.quick_add_open = true;
		self.quick_add_selected = 0;
		self.quick_add_pin_ctx = None;
		self.quick_add_field = new_field("");
	}

	pub fn open_quick_add_for_pin(&mut self, ctx: PinDropContext) {
		self.commit_active_field();
		self.quick_add_open = true;
		self.quick_add_selected = 0;
		self.quick_add_pin_ctx = Some(ctx);
		self.quick_add_field = new_field("");
	}

	pub fn close_quick_add(&mut self) {
		self.quick_add_open = false;
		self.quick_add_selected = 0;
		self.quick_add_field = None;
		self.quick_add_pin_ctx = None;
	}

	pub fn open_cmd_palette(&mut self) {
		self.commit_active_field();
		self.close_quick_add();
		self.cmd_palette_open = true;
		self.cmd_palette_here = false;
		self.cmd_palette_selected = 0;
		self.cmd_palette_field = new_field("");
	}

	pub fn close_cmd_palette(&mut self) {
		self.cmd_palette_open = false;
		self.cmd_palette_selected = 0;
		self.cmd_palette_field = None;
	}

	/// いま見ている一覧を探す。一覧を絞る欄が無い画面では、機能の検索が受け持つ。
	pub fn find_here(&mut self) {
		if self.tab == Tab::System && self.pref == Pref::Records {
			self.apply(Action::FocusField(FieldId::LogSearch));
		} else if self.tab == Tab::Connect && self.current_partner() == Partner::Speech && self.words.book.is_some() {
			self.apply(Action::FocusField(FieldId::WordSurface));
		} else {
			self.open_cmd_palette();
			self.cmd_palette_here = self.tab == Tab::Flowgraph && !self.flow_full.nodes.is_empty();
		}
	}

	/// 開いている配線のうち、名前・番号・種類・値に言葉を含むノード。
	fn nodes_here(&self) -> Vec<&unuit_flow::FlowNode> {
		let word = search_word(&self.cmd_palette_field).trim().to_lowercase();
		let has = |text: &str| text.to_lowercase().contains(&word);
		self.flow_full
			.nodes
			.iter()
			.filter(|n| has(&n.title) || has(&n.id) || has(&n.subtitle) || n.body_preview.as_deref().is_some_and(has) || n.chips.iter().any(|c| has(&c.0)))
			.collect()
	}

	/// 記録に、探している言葉が入っているか。
	pub fn log_matches(&self, text: &str) -> bool {
		let word = self.field_text(FieldId::LogSearch).trim().to_lowercase();
		word.is_empty() || text.to_lowercase().contains(&word)
	}

	pub fn cmd_palette_items(&self) -> Vec<(String, String, bool)> {
		if self.cmd_palette_here {
			return self.nodes_here().into_iter().map(|n| (n.title.clone(), n.body_preview.clone().unwrap_or_else(|| n.id.clone()), false)).collect();
		}
		let is_ja = self.i18n.is_japanese();
		let mut out: Vec<(String, String, bool)> = search_features(search_word(&self.cmd_palette_field))
			.into_iter()
			.map(|e| {
				let area = if is_ja { e.area_ja } else { e.area_en }.to_string();
				let label = if is_ja { e.label_ja } else { e.label_en }.to_string();
				(area, label, false)
			})
			.collect();
		let q = search_word(&self.cmd_palette_field).trim().to_ascii_lowercase();
		if !q.is_empty() {
			for f in &self.flow_files {
				if f.fq.to_ascii_lowercase().contains(&q) {
					out.push(("Flow".into(), f.fq.clone(), true));
				}
			}
		} else {
			for f in self.flow_files.iter().take(4) {
				out.push(("Flow".into(), f.fq.clone(), true));
			}
		}
		out
	}

	pub fn execute_cmd_palette(&mut self, index: usize) {
		if self.cmd_palette_here {
			let id = self.nodes_here().get(index).map(|n| n.id.clone());
			self.close_cmd_palette();
			if let Some(id) = id {
				self.flow_ctrl.select_nodes([self.shown(id)]);
				self.apply(Action::FocusSelection);
			}
			return;
		}
		let feat_matches = search_features(search_word(&self.cmd_palette_field));
		if let Some(entry) = feat_matches.get(index) {
			let target = entry.target;
			self.close_cmd_palette();
			match target {
				SearchTarget::Do(action) => {
					if action == Action::OpenQuickAdd {
						self.apply(Action::SelectTab(Tab::Flowgraph));
					}
					self.apply(action);
				}
				SearchTarget::Recipe(id) => {
					if let Some(can) = recipe_place(id, &self.flow_files) {
						self.apply(Action::SelectCan(can));
					}
				}
			}
			return;
		}
		let graph_offset = index.saturating_sub(feat_matches.len());
		let q = search_word(&self.cmd_palette_field).trim().to_ascii_lowercase();
		let target_idx = self
			.flow_files
			.iter()
			.enumerate()
			.filter(|(_, f)| q.is_empty() || f.fq.to_ascii_lowercase().contains(&q))
			.nth(graph_offset)
			.map(|(i, _)| i);
		self.close_cmd_palette();
		if let Some(i) = target_idx {
			self.open_graph(i);
		}
	}

	pub fn push_trial_outcome(&mut self, outcome: TrialOutcome) {
		self.trial_history.insert(0, outcome);
		if self.trial_history.len() > 8 {
			self.trial_history.truncate(8);
		}
	}

	pub fn insert_quick_add(&mut self, index: usize) {
		let items = self.filtered_quick_add();
		let Some(AddItem { feature, port: auto_port, .. }) = items.get(index).cloned() else {
			self.close_quick_add();
			return;
		};
		let pin_ctx = self.quick_add_pin_ctx.take();
		let preferred = if let Some(ctx) = &pin_ctx {
			[ctx.drop_world[0] - 20.0, ctx.drop_world[1] - 40.0]
		} else if let Some(rect) = self.last_canvas_rect {
			let c = self.flow_ctrl.viewport.screen_to_world(rect, [rect.center().0, rect.center().1]);
			[c[0] - 120.0, c[1] - 50.0]
		} else {
			[120.0, 120.0]
		};
		// 端の余白と、下の道具の分を除いた範囲。
		let seen = self.last_canvas_rect.map_or([preferred[0], preferred[1], preferred[0], preferred[1]], |r| {
			let [a, b] = [[r.x + 20.0, r.y + 20.0], [r.right() - 20.0, r.bottom() - 60.0]].map(|p| self.flow_ctrl.viewport.screen_to_world(r, p));
			[a[0], a[1], b[0], b[1]]
		});
		let mut pos = wiring::free_spot(&self.flow_scene, preferred, seen);
		let snap = self.flow_ctrl.grid_snap;
		if snap > 0.0 {
			pos = [(pos[0] / snap).round() * snap, (pos[1] / snap).round() * snap];
		}
		let slug = feature.rsplit('.').next().unwrap_or("node");
		let single = pin_ctx.as_ref().is_some_and(|ctx| match (ctx.from_side, &auto_port) {
			(PortSide::Input, _) => self.single_input(&ctx.from_node, &ctx.from_port),
			_ => false,
		});
		if let Some(doc) = &mut self.active_doc {
			if let Some(new_id) = doc.add_node(slug, &feature, pos) {
				if let (Some(ctx), Some(target_port)) = (pin_ctx, auto_port) {
					match ctx.from_side {
						PortSide::Output => {
							let _ = doc.add_edge(&ctx.from_node, &ctx.from_port, &new_id, &target_port, false);
						}
						PortSide::Input => {
							let _ = doc.add_edge(&new_id, &target_port, &ctx.from_node, &ctx.from_port, single);
						}
					}
				}
				let places = self.places_after(&[]);
				if let (Some(_), Some(doc)) = (self.flow_places.take(), &mut self.active_doc) {
					doc.place_with_last_change(&places);
				}
				self.rebuild_flow_scene(false);
				self.flow_ctrl.select_nodes([self.shown(new_id)]);
				self.sync_view();
			}
		}
		self.close_quick_add();
	}

	/// Trigger a bounded BFS visual pulse wave downstream from `start_node`.
	pub fn ignite_pulse_from(&mut self, start_node: &str) {
		let mut queue = VecDeque::new();
		queue.push_back((start_node.to_string(), 1.0f32));
		self.node_pulses.insert(start_node.to_string(), 1.0);
		while let Some((nid, strength)) = queue.pop_front() {
			if strength < 0.45 {
				continue;
			}
			for e in &self.flow_full.edges {
				if e.from_node == nid {
					let next_s = (strength - 0.16).max(0.0);
					let entry = self.node_pulses.entry(e.to_node.clone()).or_insert(0.0);
					if next_s > *entry {
						*entry = next_s;
						queue.push_back((e.to_node.clone(), next_s));
					}
				}
			}
		}
		self.rebuild_flow_scene(false);
	}

	pub fn decay_pulses(&mut self, dt_secs: f32) -> bool {
		if self.node_pulses.is_empty() {
			return false;
		}
		let drop = dt_secs * 0.42;
		let mut changed = false;
		self.node_pulses.retain(|_, v| {
			*v -= drop;
			changed = true;
			*v > 0.02
		});
		if changed {
			self.flow_ctrl.tick_animation(dt_secs);
			self.rebuild_flow_scene(false);
		}
		changed
	}

	/// 選んでいるノードの値。
	pub fn selected_props(&self) -> Vec<PropRow> {
		let (Some(id), Some(doc)) = (self.flow_ctrl.selected_nodes().first(), &self.active_doc) else { return Vec::new() };
		let own = doc.prop_rows(id, &self.catalog);
		// 畳んだ値は、使う側の値として変えられる。
		let Some(node) = self.flow_full.node(id) else { return own };
		let mut rows = Vec::new();
		for port in &node.inputs {
			for e in self.flow_full.edges.iter().filter(|e| &e.to_node == id && e.to_port == port.name && self.flow_folded.contains_key(&e.from_node)) {
				let others = self.flow_full.edges.iter().filter(|o| o.from_node == e.from_node).count() - 1;
				rows.extend(doc.prop_rows(&e.from_node, &self.catalog).into_iter().map(|row| PropRow {
					label: port.label.clone(),
					note: if others == 0 { String::new() } else { self.tr(Msg::StudioShared).replace("{n}", &others.to_string()) },
					..row
				}));
			}
		}
		rows.extend(own);
		rows
	}

	/// 開いている配線の問題。保存した直後の答えを、定期の確認より優先する。
	pub fn flow_problems(&self) -> &[FlowProblem] {
		if self.rejected.is_empty() { &self.api.problems } else { &self.rejected }
	}

	/// 配線の一覧を読み直す。開いている物は選んだまま残し、何も開いていなければ最初の1つを開く。
	pub fn rescan_flows(&mut self) {
		let open = self.active_doc.as_ref().map(|d| d.path.clone());
		let here = open.or_else(|| self.flow_files.get(self.selected_graph).map(|f| f.path.clone()));
		(self.flow_root, self.flow_files) = discover_flowgraphs();
		self.refresh_flows();
		match self.flow_files.iter().position(|f| Some(&f.path) == here.as_ref()) {
			Some(index) => self.selected_graph = index,
			None if self.active_doc.as_ref().is_some_and(|d| d.is_dirty() || d.is_draft()) => self.selected_graph = usize::MAX,
			None => self.load_graph(0, false),
		}
	}

	/// 本体が開くプロファイルへ、画面の配線と番号を合わせる。
	fn follow_profile(&mut self) {
		let (id, dir) = active_profile_info();
		if let Some(port) = detect_profile_api_port(dir.as_deref()) {
			self.settings.api_port = port;
		}
		let changed = self.profile_id != id || self.profile_dir != dir;
		if changed && !self.active_doc.as_ref().is_some_and(LocalFlowDoc::is_dirty) {
			(self.profile_id, self.profile_dir) = (id, dir);
			(self.flow_root, self.flow_files) = discover_flowgraphs();
			self.clear_score();
			self.can = None;
			self.refresh_flows();
			self.prep.wanted = None;
			self.stored_preps();
			if self.flow_files.is_empty() {
				self.active_doc = None;
			} else {
				self.load_graph(0, false);
			}
		}
	}

	/// お知らせを片付ける時刻。過ぎていれば消して `None`。
	pub fn age_toast(&mut self) -> Option<std::time::Instant> {
		let Some(text) = &self.toast else {
			self.toast_seen = None;
			return None;
		};
		let now = std::time::Instant::now();
		let since = match &self.toast_seen {
			Some((seen, at)) if seen == text => *at,
			_ => {
				self.toast_seen = Some((text.clone(), now));
				now
			}
		};
		let until = since + std::time::Duration::from_secs(if self.toast_action.is_some() { 12 } else { 6 });
		if now >= until {
			(self.toast, self.toast_action, self.toast_seen) = (None, None, None);
			return None;
		}
		Some(until)
	}

	pub fn is_running(&self) -> bool {
		self.engine_running || self.api.online
	}

	pub fn needs_first_purpose(&self) -> bool {
		if self.preview_mode {
			return self.sample_first;
		}
		!self.flow_files.iter().any(|f| f.source_label != "example" && !f.is_module)
	}

	pub fn score_now(&self) -> f64 {
		if self.preview_mode { SAMPLE_NOW } else { score::unix_now() }
	}

	pub fn selected_chain(&self) -> Option<&Chain> {
		self.pinned_cause.and_then(|cause| self.score.chain(cause)).or_else(|| self.score.chains.back())
	}

	/// 左右キーで隣の出来事へ移る。最新まで来たら固定をやめて追従に戻る。
	pub fn walk_chains(&mut self, step: isize) {
		let Some(current) = self.selected_chain().map(|c| c.cause) else { return };
		let Some(index) = self.score.chains.iter().position(|c| c.cause == current) else { return };
		let last = self.score.chains.len() - 1;
		let next = index.saturating_add_signed(step).min(last);
		self.pinned_cause = (next != last).then(|| self.score.chains[next].cause);
	}

	pub fn flow_of_chain(&self, chain: &Chain) -> Option<usize> {
		let node = chain.steps.iter().find_map(|s| s.node().split_once("::"))?.0;
		self.flow_files.iter().position(|f| f.fq == node)
	}

	pub fn worker_stopped(&self) -> bool {
		self.api.issues.iter().any(|issue| issue.component == "flowgraph_worker")
	}

	/// 止まっている段。最後の実行の失敗と、本体が把握している問題の両方から決める。
	pub fn faulty_lanes(&self) -> Vec<Lane> {
		let mut lanes: Vec<Lane> = self.score.faults.keys().copied().collect();
		lanes.extend(self.api.issues.iter().filter_map(|issue| score::lane_of_component(&issue.component)));
		// 名前やログインが済んでいなければ、Twitch の段には何も届かない。動いていると見せない。
		if self.links.twitch_missing() {
			lanes.extend(self.configured_lanes.iter().filter(|lane| matches!(lane, Lane::Chat | Lane::Reward | Lane::Reply)));
		}
		lanes.sort();
		lanes.dedup();
		lanes
	}

	/// 最初に直すべき段の、次の一手。
	pub fn remedy(&self) -> Option<Remedy> {
		if !self.api.online {
			return None;
		}
		if self.worker_stopped() {
			return Some(Remedy::Reload);
		}
		if !self.api.problems.is_empty() {
			return Some(Remedy::OpenWiring);
		}
		// 見出しの説明と同じ段を直す。
		let lane = *self.faulty_lanes().first()?;
		let Some(fault) = self.score.faults.get(&lane) else {
			return Some(Remedy::CheckLinks);
		};
		let wanted = match lane {
			Lane::Speech => fault.engine.to_ascii_lowercase(),
			Lane::Avatar | Lane::Camera => "avatar".into(),
			Lane::Obs => "obs".into(),
			_ => String::new(),
		};
		let app = self.api.managed_apps.iter().find(|app| {
			!wanted.is_empty() && (app.id.to_ascii_lowercase().contains(&wanted) || app.label.to_ascii_lowercase().contains(&wanted))
		});
		Some(match app {
			Some(app) if !app.running => Remedy::StartApp(app.id.clone(), app.label.clone()),
			_ if lane == Lane::Speech => Remedy::TestSpeech,
			_ => Remedy::CheckLinks,
		})
	}

	/// 「いま配信はどうなっているか」への一文の答えと、補足。
	pub fn live_answer(&self) -> (String, String) {
		if let Some(trouble) = self.trouble() {
			return trouble;
		}
		let count = self.flow_files.iter().filter(|f| !f.is_module && !self.prep.rests(&f.fq)).count().to_string();
		let title = self.tr(Msg::LiveTitle).to_string();
		let mut sub = match self.prep_now() {
			Some(name) => self.tr(Msg::LiveSubPrep).replace("{name}", &name),
			None => self.tr(Msg::LiveSub).to_string(),
		}
		.replace("{count}", &count);
		if self.api.diagnostics_count > 0 {
			sub.push_str(&self.tr(Msg::LiveDiagnostics).replace("{count}", &self.api.diagnostics_count.to_string()));
		}
		(title, sub)
	}

	/// AI が返事できない訳のうち、利用者が直せるもの。
	pub fn ai_fault(&self) -> Option<Msg> {
		let issue = self.api.issues.iter().find(|issue| issue.component == "ai_reaction")?;
		Some(match issue.code.as_str() {
			"quota_exhausted" => Msg::AiFaultQuota,
			"plan_limit" => Msg::AiFaultPlan,
			"plan_unavailable" => Msg::AiFaultNoPlan,
			"login" => Msg::AiFaultLogin,
			"authentication" => Msg::AiFaultKey,
			"rate_limited" => Msg::AiFaultBusy,
			"provider_unavailable" | "transport" => Msg::AiFaultAway,
			_ => return None,
		})
	}

	/// 動いていないか、直す所があれば、その一文と補足。
	pub fn trouble(&self) -> Option<(String, String)> {
		let count = self.flow_files.iter().filter(|f| !f.is_module && !self.prep.rests(&f.fq)).count().to_string();
		let say = |title: Msg, sub: Msg| (self.tr(title).to_string(), self.tr(sub).replace("{count}", &count));
		if !self.is_running() {
			return Some(say(Msg::LiveStoppedTitle, Msg::LiveStoppedSub));
		}
		if !self.api.online {
			return Some(say(Msg::LiveStartingTitle, Msg::LiveStartingSub));
		}
		if self.worker_stopped() {
			return Some(say(Msg::LiveWorkerTitle, Msg::LiveWorkerSub));
		}
		if !self.api.problems.is_empty() {
			return Some(say(Msg::LiveWiringTitle, Msg::LiveWiringSub));
		}
		let faults = self.faulty_lanes();
		let only_twitch = faults.iter().all(|lane| matches!(lane, Lane::Chat | Lane::Reward | Lane::Reply) && !self.score.faults.contains_key(lane));
		if self.links.twitch_missing() && !faults.is_empty() && only_twitch {
			return Some(say(Msg::LiveTwitchTitle, Msg::LiveTwitchSub));
		}
		if let Some(lane) = faults.first() {
			let engine = self.score.faults.get(lane).map(|fault| fault.engine.as_str()).unwrap_or_default();
			let issue = self.api.issues.iter().find(|issue| score::lane_of_component(&issue.component) == Some(*lane));
			let name = self.tr(crate::ui::lane_name(*lane));
			let title = if faults.len() == 1 {
				self.tr(Msg::LiveFaultTitle).replace("{name}", name)
			} else {
				self.tr(Msg::LiveFaultsTitle).replace("{count}", &faults.len().to_string())
			};
			let ai_reason = self.ai_fault().filter(|_| *lane == Lane::Ai);
			let sub = if faults.len() > 1 {
				let names: Vec<&str> = faults.iter().map(|lane| self.tr(crate::ui::lane_name(*lane))).collect();
				let and = if self.i18n.is_japanese() { "、" } else { ", " };
				self.tr(Msg::LiveFaultsSub).replace("{names}", &names.join(and))
			} else if *lane == Lane::Speech && !engine.is_empty() {
				self.tr(Msg::LiveFaultSpeechSub).replace("{engine}", &engine.to_uppercase())
			} else if let Some(reason) = ai_reason {
				self.tr(reason).to_string()
			} else if let Some(issue) = issue.filter(|_| self.i18n.is_japanese()) {
				issue.impact.clone()
			} else {
				self.tr(Msg::LiveFaultSub).to_string()
			};
			return Some((title, sub));
		}
		None
	}

	pub fn palette(&self) -> ResolvedPalette {
		let id = self.theme_pref.resolve(self.os_dark);
		ResolvedPalette::build(id, AppKeyColor::UN_CONNECT, self.richness)
	}

	pub fn load_graph(&mut self, index: usize, force_layout: bool) {
		let Some(entry) = self.flow_files.get(index) else { return };
		match LocalFlowDoc::load(&entry.fq, &entry.path) {
			Ok(doc) => self.show_doc(doc, index, force_layout),
			Err(e) => {
				// 読めない配線も「ない」とは言わない。
				let problem = FlowProblem { fq: entry.fq.clone(), node: String::new(), text: e };
				self.push_log(LogLevel::Error, format!("Failed to load {}: {}", problem.fq, problem.text));
				(self.active_doc, self.selected_graph) = (None, index);
				(self.flow_full, self.flow_scene) = Default::default();
				self.flow_folded.clear();
				self.flow_ctrl.clear_selection();
				self.unreadable = Some(problem);
			}
		}
	}

	fn show_doc(&mut self, doc: LocalFlowDoc, index: usize, force_layout: bool) {
		self.unreadable = None;
		self.active_doc = Some(doc);
		self.selected_graph = index;
		self.flow_ctrl.clear_selection();
		(self.flow_opened, self.flow_places) = Default::default();
		self.rebuild_flow_scene(force_layout);
		self.unfold_crowd(force_layout);
		self.pending_fit = true;
		if let Some(rect) = self.last_canvas_rect {
			self.flow_ctrl.fit_scene(rect, &self.flow_scene);
			self.pending_fit = false;
		}
	}

	/// 書いてある配線から、図を作り直す。`arrange` なら、読みやすく並べ直して見せる。
	pub fn rebuild_flow_scene(&mut self, arrange: bool) {
		if let Some(doc) = &self.active_doc {
			let overlay = SceneOverlay {
				inactive_nodes: self.api.inactive_exec_nodes.clone(),
				node_warnings: self.flow_problems().iter().map(|p| (format!("{}::{}", p.fq, p.node), p.text.clone())).collect(),
				node_pulses: self.node_pulses.clone(),
				names: SceneNames {
					unknown: self.tr(Msg::NodeUnknown).to_string(),
					gone: self.tr(Msg::NodeGone).to_string(),
					japanese: self.i18n.is_japanese(),
				},
				flows: self.flow_map.clone(),
			};
			self.flow_full = doc.to_scene_with_overlay(self.flow_root.as_deref(), &self.catalog, &overlay);
			let mut look = wiring::Look { detail: self.flow_look.detail, record: self.tr(Msg::FlowRecord).to_string(), ..Default::default() };
			for node in self.flow_full.nodes.iter().filter(|n| n.kind == unuit_flow::NodeKind::Regular) {
				let feature = doc.node_feature(&node.id).unwrap_or_default();
				if feature == "flowgraph.util.log" {
					look.logs.insert(node.id.clone());
				}
				let rows = doc.prop_rows(&node.id, &self.catalog);
				if feature.starts_with("flowgraph.literal.") {
					look.values.extend(rows.into_iter().next().map(|row| {
						let text = match row.text.as_str() {
							"true" if row.ty == "bool" && overlay.names.japanese => "はい".into(),
							"false" if row.ty == "bool" && overlay.names.japanese => "いいえ".into(),
							_ => row.text,
						};
						(node.id.clone(), text)
					}));
				} else if let Some(row) = rows.into_iter().find(|r| r.is_set && !r.text.trim().is_empty()) {
					look.notes.insert(node.id.clone(), row.text);
				}
			}
			self.flow_look = look;
			if arrange {
				self.unfold_crowd(true);
			}
			self.show_view();
		}
	}

	fn show_view(&mut self) {
		let view = wiring::view(&self.flow_full, &self.flow_look, &self.flow_opened, self.flow_places.as_ref());
		(self.flow_scene, self.flow_folded) = (view.scene, view.folded);
	}

	/// 書いてある場所のままでは重なって読めない時（`always` なら必ず）、図の上だけ並べ直す。
	fn unfold_crowd(&mut self, always: bool) {
		let plain = wiring::view(&self.flow_full, &self.flow_look, &Opened::default(), None).scene;
		self.flow_places = (always || wiring::crowded(&plain)).then(|| wiring::arrange(&plain));
		self.show_view();
	}

	/// 選んだノードと、線を重ねているノードを広げる。
	pub fn sync_view(&mut self) {
		let node = match self.flow_ctrl.selected_nodes() {
			[one] => Some(one.clone()),
			_ => None,
		};
		let wire = self.flow_ctrl.pending_wire().map(|w| (w.from_node.clone(), w.from_port.clone(), w.from_side));
		let over = self.flow_opened.over.clone().filter(|_| wire.is_some());
		let next = Opened { node, wire, over };
		if next != self.flow_opened {
			self.flow_opened = next;
			self.show_view();
		}
	}

	/// 線を引いている間、下にあるノードの、つなげる接点を出す。
	pub fn follow_wire(&mut self, at: [f32; 2]) {
		let (Some(wire), Some(rect)) = (self.flow_ctrl.pending_wire(), self.last_canvas_rect) else { return };
		let p = self.flow_ctrl.viewport.screen_to_world(rect, at);
		let from = wire.from_node.clone();
		let under = self.flow_scene.nodes.iter().rev().find(|n| {
			let s = estimate_node_size(n);
			(n.pos[0] - 14.0..=n.pos[0] + s[0] + 14.0).contains(&p[0]) && (n.pos[1]..=n.pos[1] + s[1]).contains(&p[1])
		});
		let over = under.map(|n| n.id.clone()).filter(|id| *id != from);
		if over != self.flow_opened.over {
			self.flow_opened.over = over;
			self.show_view();
		}
	}

	/// 畳んであるノードなら、それを見せているノード。
	fn shown(&self, id: String) -> String {
		self.flow_folded.get(&id).cloned().unwrap_or(id)
	}

	/// 動かした後の、全部のノードの場所。畳んだノードは、見せているノードに付いて動く。
	fn places_after(&self, moves: &[(String, [f32; 2])]) -> Places {
		let mut all = self.flow_places.clone().unwrap_or_default();
		all.extend(moves.iter().cloned());
		for (id, host) in &self.flow_folded {
			let (Some(to), Some(from), Some(own)) = (all.get(host), self.flow_full.node(host), self.flow_full.node(id)) else { continue };
			let at = [own.pos[0] + to[0] - from.pos[0], own.pos[1] + to[1] - from.pos[1]];
			all.insert(id.clone(), at);
		}
		all
	}

	/// 動かした場所を書く。並べ直して見せていたなら、見えているとおりに全部を書く。
	fn place(&mut self, moves: &[(String, [f32; 2])]) {
		let moves: Vec<_> = self.places_after(moves).into_iter().collect();
		if self.active_doc.as_mut().is_some_and(|doc| doc.commit_node_moves(&moves)) {
			self.flow_places = None;
			self.rebuild_flow_scene(false);
		}
	}

	/// 元に戻した後。場所が変わった時だけ、重なりを見直す。
	fn after_step(&mut self) {
		let spots = |scene: &FlowScene| scene.nodes.iter().map(|n| (n.id.clone(), n.pos)).collect::<Places>();
		let before = spots(&self.flow_full);
		self.rebuild_flow_scene(false);
		let after = spots(&self.flow_full);
		if before.iter().any(|(id, at)| after.get(id).is_some_and(|now| now != at)) {
			self.unfold_crowd(false);
		}
		self.flow_ctrl.prune_selection(&self.flow_scene);
		self.sync_view();
	}

	pub fn apply_flow_commands(&mut self, cmds: Vec<FlowCommand>) {
		for cmd in cmds {
			match cmd {
				FlowCommand::CommitNodeMoves(moves) | FlowCommand::CommitGroupMove { moves, .. } => self.place(&moves),
				FlowCommand::Connect { from_node, from_port, to_node, to_port } => {
					// 両端がほかの配線にある線は、ここには書かない。
					if from_node.contains("::") && to_node.contains("::") {
						continue;
					}
					if can_connect(&self.flow_full, &from_node, &from_port, &to_node, &to_port).allowed {
						let single = self.single_input(&to_node, &to_port);
						if let Some(doc) = &mut self.active_doc {
							if doc.add_edge(&from_node, &from_port, &to_node, &to_port, single) {
								self.rebuild_flow_scene(false);
							}
						}
					}
				}
				// 札の上で離した時は、つなげる口が1つならそこへつなぐ。
				FlowCommand::DropWireOnCanvas { from_node, from_port, from_side, .. } if self.flow_opened.over.is_some() => {
					let over = self.flow_opened.over.take().unwrap_or_default();
					let Some(node) = self.flow_full.node(&over) else { continue };
					let (ports, out) = if from_side == PortSide::Output { (&node.inputs, true) } else { (&node.outputs, false) };
					let line = |port: &str| {
						let (own, other) = ((from_node.clone(), from_port.clone()), (over.clone(), port.to_string()));
						if out { (own, other) } else { (other, own) }
					};
					let mut fits = ports.iter().map(|p| line(&p.name)).filter(|(a, b)| can_connect(&self.flow_full, &a.0, &a.1, &b.0, &b.1).allowed);
					if let (Some((a, b)), None) = (fits.next(), fits.next()) {
						drop(fits);
						self.apply_flow_commands(vec![FlowCommand::Connect { from_node: a.0, from_port: a.1, to_node: b.0, to_port: b.1 }]);
					}
				}
				FlowCommand::DropWireOnCanvas { from_node, from_port, from_side, world_pos, .. } => {
					let from_type = self
						.flow_full
						.node(&from_node)
						.and_then(|n| {
							let ports = match from_side {
								PortSide::Output => &n.outputs,
								PortSide::Input => &n.inputs,
							};
							ports.iter().find(|p| p.name == from_port)
						})
						.and_then(|p| p.type_label.clone())
						.unwrap_or_else(|| "any".into());
					self.open_quick_add_for_pin(PinDropContext {
						from_node,
						from_port,
						from_side,
						from_type,
						drop_world: world_pos,
					});
				}
				FlowCommand::DisconnectPort { node_id, port_name, side } => {
					if let Some(doc) = &mut self.active_doc {
						if doc.disconnect_port(&node_id, &port_name, side) {
							self.rebuild_flow_scene(false);
						}
					}
				}
				FlowCommand::NodeButton { node_id, kind: unuit_flow::NodeButtonKind::Trigger } => {
					self.ignite_pulse_from(&node_id);
					self.pending_cmds.push(BackendCmd::TriggerNode {
						api_port: self.settings.api_port,
						instance_id: self.api.instance_id.clone(),
						graph_fq: self.active_doc.as_ref().map(|d| d.fq.clone()).unwrap_or_default(),
						node_id,
					});
				}
				FlowCommand::NodeButton { node_id, kind: unuit_flow::NodeButtonKind::OpenGraph } => {
					let fq = self.active_doc.as_ref().and_then(|d| d.opens(&node_id, &self.flow_map));
					if let Some(index) = self.flow_files.iter().position(|f| Some(&f.fq) == fq.as_ref()) {
						self.open_graph(index);
					}
				}
				FlowCommand::NodeButton { node_id, kind: unuit_flow::NodeButtonKind::Delete } => {
					if let Some(doc) = &mut self.active_doc {
						if doc.delete_items(&[node_id], &[]) {
							self.flow_ctrl.clear_selection();
							self.rebuild_flow_scene(false);
						}
					}
				}
				FlowCommand::Delete { mut node_ids, edge_ids } => {
					node_ids.extend(wiring::left_behind(&self.flow_full, &self.flow_folded, &node_ids));
					if edge_ids.iter().any(|id| id.starts_with(ELSEWHERE)) {
						self.say(Msg::ToastWireElsewhere);
					}
					if let Some(doc) = &mut self.active_doc {
						if doc.delete_items(&node_ids, &edge_ids) {
							self.flow_ctrl.clear_selection();
							self.rebuild_flow_scene(false);
						}
					}
				}
				FlowCommand::AutoLayout => {
					self.unfold_crowd(true);
					self.place(&[]);
					if let Some(rect) = self.last_canvas_rect {
						self.flow_ctrl.fit_scene(rect, &self.flow_scene);
					}
				}
				FlowCommand::FitView => {
					if let Some(rect) = self.last_canvas_rect {
						self.flow_ctrl.fit_scene(rect, &self.flow_scene);
					}
				}
				_ => {}
			}
		}
		self.sync_view();
	}

	/// 本体が動いていれば、検査と控えのある本体の保存を使う。止まっている時だけ自分で書く。
	pub fn save_active_graph(&mut self, overwrite: bool) {
		self.commit_active_field();
		if self.preview_mode || self.saving_flow {
			return;
		}
		let Some(doc) = &mut self.active_doc else { return };
		if doc.is_draft() {
			return self.save_draft();
		}
		if self.api.online {
			self.pending_cmds.push(BackendCmd::SaveFlow {
				api_port: self.settings.api_port,
				fq: doc.fq.clone(),
				root: root_identity(self.flow_root.as_deref()),
				content: doc.render_toml(),
				expected: (!overwrite).then(|| doc.saved_text().to_string()),
			});
			self.saving_flow = true;
			return;
		}
		match doc.save_offline(overwrite) {
			Ok(true) => {
				self.say(Msg::ToastSaved);
				self.after_save();
			}
			Ok(false) => self.ask = Some(Ask::Changed),
			Err(e) => self.save_failed(e),
		}
	}

	/// 初めての保存。レシピを足す時と同じく、ファイルを置いてから本体に読んでもらう。
	fn save_draft(&mut self) {
		// 本体が読む置き場所として、まだ書かれていないことがある。
		if self.flow_home().is_none() {
			self.leaving = None;
			return;
		}
		let Some(doc) = &mut self.active_doc else { return };
		if let Err(e) = doc.save_offline(false) {
			return self.save_failed(e);
		}
		if self.api.online {
			self.pending_cmds.push(BackendCmd::Reload { api_port: self.settings.api_port });
		}
		self.say(Msg::ToastSaved);
		self.rescan_flows();
		self.rebuild_flow_scene(false);
		self.after_save();
	}

	/// 新しいフローを、下書きとして開く。保存するまでは動かないので、写しが元と二重に働くことはない。
	fn open_draft(&mut self, copy: bool) {
		let Some(root) = self.flow_home() else { return };
		let source = self.active_doc.as_ref().filter(|_| copy).map(|d| (d.fq.clone(), d.path.clone()));
		let made = match source {
			Some((fq, path)) => std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display())).and_then(|raw| {
				let title = self.tr(Msg::FlowCopyName).replace("{name}", &self.flow_title(self.selected_graph));
				let (fq, path) = free_name(&root, &fq);
				LocalFlowDoc::draft(fq, path, &title, Some(&raw))
			}),
			None => {
				let (fq, path) = free_name(&root, "own/flow");
				LocalFlowDoc::draft(fq, path, self.tr(Msg::FlowNewName), None)
			}
		};
		match made {
			Ok(doc) => self.show_doc(doc, usize::MAX, false),
			Err(e) => self.save_failed(e),
		}
		self.apply(Action::SelectTab(Tab::Flowgraph));
	}

	/// 開いている配線を消してよいか。書き込む相手が分かっていて、控えを残せる時だけ。
	pub fn can_remove_graph(&self) -> bool {
		self.api.online && !self.saving_flow && self.active_doc.as_ref().is_some_and(|d| !d.is_draft())
	}

	fn flow_removed(&mut self, fq: String, result: Result<FlowReport, SaveError>) {
		self.saving_flow = false;
		match result {
			Ok(report) => {
				let title = self.flow_title(self.selected_graph);
				if self.active_doc.as_ref().is_some_and(|d| d.fq == fq) {
					self.active_doc = None;
					(self.flow_full, self.flow_scene) = Default::default();
					self.flow_folded.clear();
					self.flow_ctrl.clear_selection();
				}
				self.rescan_flows();
				self.push_log(LogLevel::Info, format!("Removed {fq}"));
				self.flow_reloaded(report, Msg::ToastSavedLive);
				if self.rejected.is_empty() {
					self.toast = Some(self.tr(Msg::ToastFlowRemoved).replace("{name}", &title));
					self.toast_action = Some((self.tr(Msg::ToastOpenPast).to_string(), Action::SelectPref(Pref::History)));
				}
			}
			Err(SaveError::Changed) => self.ask = Some(Ask::Changed),
			Err(SaveError::Other(reason)) => self.save_failed(reason),
		}
	}

	fn say(&mut self, msg: Msg) {
		(self.toast, self.toast_action) = (Some(self.tr(msg).to_string()), None);
	}

	fn save_failed(&mut self, reason: String) {
		self.leaving = None;
		self.push_log(LogLevel::Error, format!("Save failed: {reason}"));
		(self.toast, self.toast_action) = (Some(self.tr(Msg::ToastSaveFailed).replace("{reason}", &reason)), None);
	}

	fn after_save(&mut self) {
		self.refresh_flows();
		if let Some(next) = self.leaving.take() {
			self.go(next);
		}
	}

	fn flow_saved(&mut self, fq: String, content: String, result: Result<FlowReport, SaveError>) {
		self.saving_flow = false;
		match result {
			Ok(report) => {
				if let Some(doc) = self.active_doc.as_mut().filter(|d| d.fq == fq) {
					doc.mark_saved(content);
				}
				self.push_log(LogLevel::Info, format!("Saved {fq}"));
				self.flow_reloaded(report, Msg::ToastSavedLive);
				self.after_save();
			}
			Err(SaveError::Changed) => {
				self.leaving = None;
				self.ask = Some(Ask::Changed);
			}
			Err(SaveError::Other(reason)) => self.save_failed(reason),
		}
	}

	/// 受け付けられなければ、理由と場所を残す。本体は前の配線で動き続ける。
	fn flow_reloaded(&mut self, report: FlowReport, done: Msg) {
		self.links.waiting_restart |= report.restart_required;
		self.rejected = if report.ok { Vec::new() } else { report.problems };
		if report.ok {
			self.say(if report.restart_required { Msg::ToastSavedRestart } else { done });
		} else {
			let mut names: Vec<String> = Vec::new();
			for problem in &self.rejected {
				let name = self.flow_files.iter().position(|f| f.fq == problem.fq).map_or_else(|| problem.fq.clone(), |i| self.flow_title(i));
				if !names.contains(&name) {
					names.push(name);
				}
			}
			let text = self.tr(Msg::RecWiring).replace("{name}", &names.join(self.tr(Msg::ListAnd)));
			self.note(true, &text);
			for problem in &self.rejected.clone() {
				self.push_log(LogLevel::Error, format!("{}::{}: {}", problem.fq, problem.node, problem.text));
			}
			self.say(Msg::ToastRejected);
		}
		self.rebuild_flow_scene(false);
	}

	/// 保存していない変更があれば先にたずねる。なければそのまま進む。
	pub fn leave(&mut self, next: Next) {
		self.commit_active_field();
		if self.active_doc.as_ref().is_some_and(LocalFlowDoc::is_dirty) && !self.preview_mode {
			self.ask = Some(Ask::Leave(next));
		} else {
			self.go(next);
		}
	}

	fn go(&mut self, next: Next) {
		match next {
			Next::Exit => self.exit_now = true,
			Next::Update if self.is_running() && self.api.live => self.ask = Some(Ask::Update),
			Next::Update => (self.exit_now, self.stop_all) = (true, self.is_running()),
			Next::Close if !self.is_running() => self.exit_now = true,
			Next::Close => match self.settings.on_close.as_str() {
				"stop" => (self.exit_now, self.stop_all) = (true, true),
				// 時計の近くに出口が無ければ、隠すと戻れなくなる。
				"hide" if self.settings.system_tray_enabled => self.hide_now = true,
				_ => (self.ask, self.remember_close) = (Some(Ask::Close), false),
			},
			Next::Graph(index) => {
				self.load_graph(index, false);
				self.follow_profile();
				self.apply(Action::SelectTab(Tab::Flowgraph));
			}
			Next::Draft(copy) => self.open_draft(copy),
		}
	}

	/// 配線を選ぶ。いま開いている物なら、編集中の内容をそのまま見せる。
	fn open_graph(&mut self, index: usize) {
		self.flow_list_open = false;
		let same = self.flow_files.get(index).is_some_and(|f| self.active_doc.as_ref().is_some_and(|d| d.fq == f.fq && d.path == f.path));
		if same {
			self.apply(Action::SelectTab(Tab::Flowgraph));
		} else if index < self.flow_files.len() {
			self.leave(Next::Graph(index));
		}
	}

	fn answer(&mut self, choice: usize) {
		if choice == 3 {
			self.remember_close = !self.remember_close;
			return;
		}
		let Some(ask) = self.ask.take() else { return };
		match (ask, choice) {
			// 保存してから進む。失敗したら、進まずに留まる。
			(Ask::Leave(next), 0) => {
				self.leaving = Some(next);
				self.save_active_graph(false);
			}
			(Ask::Leave(next), 1) => self.go(next),
			(Ask::Changed, 0) => {
				self.load_graph(self.selected_graph, false);
			}
			(Ask::Changed, 1) => self.save_active_graph(true),
			(Ask::Remove, 0) if self.can_remove_graph() => {
				if let Some(doc) = &self.active_doc {
					let (fq, expected) = (doc.fq.clone(), doc.saved_text().to_string());
					self.saving_flow = true;
					self.pending_cmds.push(BackendCmd::RemoveFlow { api_port: self.settings.api_port, fq, root: root_identity(self.flow_root.as_deref()), expected });
				}
			}
			(Ask::Update, 0) => (self.exit_now, self.stop_all) = (true, true),
			(Ask::Close, 0 | 1) => {
				if choice == 0 { (self.exit_now, self.stop_all) = (true, true) } else { self.hide_now = true }
				if self.remember_close {
					self.settings.on_close = ON_CLOSE[choice + 1].into();
				}
				// 隠した窓へ戻る入口を残す。
				self.settings.system_tray_enabled |= self.hide_now;
				self.save_settings();
			}
			_ => {}
		}
	}

	pub fn undo_graph(&mut self) {
		if let Some(doc) = &mut self.active_doc {
			if doc.undo() {
				self.after_step();
			}
		}
	}

	pub fn redo_graph(&mut self) {
		if let Some(doc) = &mut self.active_doc {
			if doc.redo() {
				self.after_step();
			}
		}
	}

	fn set_prop(&mut self, node: &str, key: &str, text: &str) {
		let Some(doc) = &mut self.active_doc else { return };
		let Some(row) = doc.prop_rows(node, &self.catalog).into_iter().find(|r| r.key == key) else { return };
		// 触っただけなら、既定の値を書き込まない。
		if row.text == text {
			return;
		}
		match doc.set_node_property(node, key, &row.ty, text) {
			Ok(changed) if changed => self.rebuild_flow_scene(false),
			Ok(_) => {}
			Err(_) => {
				let kind = if self.i18n.is_japanese() { crate::node_names::type_ja(&row.ty) } else { &row.ty };
				(self.toast, self.toast_action) = (Some(self.tr(Msg::ToastBadValue).replace("{kind}", kind)), None);
			}
		}
	}

	pub fn commit_active_field(&mut self) {
		if let Some((id, field)) = self.active_field.take() {
			let txt = field.display().text.into_owned();
			match id {
				FieldId::Login(i) => self.links.logins[i] = txt.trim().to_ascii_lowercase(),
				FieldId::AiName => {
					if let Some(draft) = &mut self.links.ai_draft {
						draft.name = txt;
					}
				}
				FieldId::AiServer => {
					if self.links.ai_draft.as_mut().is_some_and(|draft| draft.set_server(&txt)) {
						self.links.own_models = crate::setup::OwnModels::Unasked;
					}
				}
				FieldId::NodeProp(_) => {
					if let Some((node, key)) = self.editing_prop.take() {
						self.set_prop(&node, &key, &txt);
					}
				}
				FieldId::FlowTitle => {
					if self.active_doc.as_mut().is_some_and(|d| d.set_title(txt.trim())) {
						self.rebuild_flow_scene(false);
					}
				}
				FieldId::TrialName => self.trial.actor_name = txt,
				FieldId::TrialViewers => {
					if let Ok(v) = txt.trim().parse::<u32>() {
						self.trial.viewers = v.max(1);
					}
				}
				FieldId::TrialRewardTitle => {
					// 名前を書き換えたら、選んでいた報酬とは別物になる。
					if self.trial.reward_title != txt {
						self.trial.reward_id.clear();
					}
					self.trial.reward_title = txt;
				}
				FieldId::TrialMessage => self.trial.text = txt,
				FieldId::TrialTtsText => self.trial_tts_text = txt,
				FieldId::NewProfileLabel => self.new_profile_label = txt,
				FieldId::LogSearch => self.log_search = txt,
				FieldId::WordSurface => self.words.surface = crate::words::tidy(&txt),
				FieldId::WordReading => self.words.reading = crate::words::tidy(&txt),
				FieldId::Prep(field) => self.commit_prep(field, txt),
				FieldId::StageColor(i) => self.commit_stage_color(i, &txt),
			}
		} else {
			self.editing_prop = None;
		}
	}

	pub fn save_settings(&self) {
		if !self.preview_mode {
			self.settings.save();
		}
	}

	pub fn push_log(&mut self, level: LogLevel, text: impl Into<String>) {
		self.logs.push(LogLine { level, text: text.into() });
		if self.logs.len() > 400 {
			let drain = self.logs.len() - 400;
			self.logs.drain(0..drain);
		}
	}

	/// 出来事を取り直す。止まっていた印も消えるが、直ったとは限らない。
	fn clear_score(&mut self) {
		self.score.clear();
		self.seen.renew = true;
	}

	/// 受け取った内容を保存し、いま見えている画面に反映が必要かを返す。
	pub fn handle_backend_event(&mut self, ev: AppEvent) -> bool {
		// 内部ログは配信タイムラインの出来事とは別。非表示でも記録は続ける。
		let redraw = match &ev {
			AppEvent::Log(_) => self.tab == Tab::System && self.pref == Pref::Records && self.log_filter != LogFilter::Notable,
			AppEvent::Cast(_) => self.tab == Tab::Control && !self.settings.stage_symbols,
			_ => {
				self.take_event(ev);
				self.note_changes();
				return true;
			}
		};
		self.take_event(ev);
		redraw
	}

	fn take_event(&mut self, ev: AppEvent) {
		match ev {
			AppEvent::EngineState { running, pid } => {
				self.engine_running = running;
				// 始めた直後も止めた直後も、次に応答があるまでは「つながっていない」。
				self.api.online = false;
				if running {
					// 始めたばかりの本体は、保存済みの設定で動いている。
					self.links.waiting_restart = false;
					self.follow_profile();
				}
				self.engine_pid = pid;
			}
			AppEvent::ApiUpdate(snap) => {
				for nid in &snap.runtime_trace_nodes {
					self.node_pulses.entry(nid.clone()).and_modify(|v| *v = v.max(0.85)).or_insert(0.85);
				}
				if snap.online {
					self.modes_list = snap.modes.clone();
				}
				// 本体が動き出したら、保存されている設定を読む。
				let woke = snap.online && !self.api.online;
				let slept = self.api.online && !snap.online;
				let stream = (woke || self.api.live != snap.live).then_some(snap.live);
				let mic_changed = snap.voice_failed != self.api.voice_failed;
				self.api = snap;
				self.prep.mode.clone_from(&self.api.active_mode);
				match stream {
					Some(live) if !woke => self.stream_changed(live),
					// 始めたばかりの時は、終えた配信があるとは言えない。
					Some(_) => (self.prep.home, self.prep.ended) = (None, false),
					None => {}
				}
				if slept {
					self.stored_preps();
				}
				if self.tab == Tab::Connect && self.api.online {
					self.load_stage();
				}
				if self.api.online {
					self.refresh_recap();
				}
				if mic_changed && !woke {
					self.load_mic();
				}
				if woke {
					self.follow_profile();
					self.load_setup();
					self.load_prep();
				}
				self.sync_home();
				if self.tab == Tab::Flowgraph {
					self.rebuild_flow_scene(false);
				}
			}
			AppEvent::Events(rows, restarted) => {
				if restarted {
					self.clear_score();
				}
				self.score.ingest(&rows);
			}
			AppEvent::Setup(event) => self.setup_event(event),
			AppEvent::SuiteUpdate(suite) => self.suite = suite,
			AppEvent::NodeTriggered(node_id) => self.ignite_pulse_from(&node_id),
			AppEvent::TrialResult(outcome) => self.push_trial_outcome(outcome),
			AppEvent::ProfileCreated { label, ok, detail, .. } => {
				self.toast = Some(if ok { self.tr(Msg::ToastProfileMade).replace("{name}", &label) } else { self.tr(Msg::SetupFailed).to_string() });
				if ok {
					self.new_profile_label.clear();
					self.load_setup();
				}
				self.push_log(if ok { LogLevel::Info } else { LogLevel::Warn }, format!("Profile [{label}]: {detail}"));
			}
			AppEvent::CatalogUpdate(cat) => {
				self.catalog = cat;
				self.relabel();
			}
			AppEvent::FlowSaved { fq, content, result } => self.flow_saved(fq, content, result),
			AppEvent::FlowRemoved { fq, result } => self.flow_removed(fq, result),
			AppEvent::FlowReloaded(Ok(report)) => {
				// 足した時のお知らせは、続けて出しておく。
				let kept = (self.toast.take(), self.toast_action.take());
				let ok = report.ok;
				self.flow_reloaded(report, Msg::ToastSavedLive);
				if ok && kept.0.is_some() {
					(self.toast, self.toast_action) = kept;
				}
			}
			AppEvent::FlowReloaded(Err(reason)) => {
				self.push_log(LogLevel::Error, format!("Flowgraph reload: {reason}"));
				self.say(Msg::ToastReloadFailed);
			}
			AppEvent::Log(line) => self.push_log(line.level, line.text),
			AppEvent::UnpmStatus { text, is_error } => self.unpm_status = Some((text, is_error)),
			AppEvent::Cast(cast) => {
				if !self.settings.stage_symbols {
					self.cast = cast;
				}
			}
			AppEvent::TrayShow | AppEvent::TrayTogglePause | AppEvent::TrayStopEngine | AppEvent::TrayQuit | AppEvent::CloseToUpdate => {}
		}
	}

	pub fn apply(&mut self, action: Action) {
		if !matches!(action, Action::FocusField(_)) {
			self.commit_active_field();
		}
		if self.apply_page(action) {
			return;
		}
		match action {
			Action::SelectTab(tab) => {
				self.commit_active_field();
				if self.tab != tab {
					self.focused = None;
					self.toast = None;
					self.toast_action = None;
					self.flow_list_open = false;
					if matches!(tab, Tab::Connect | Tab::System) {
						self.load_setup();
					}
				}
				if tab == Tab::Prepare && self.tab != tab {
					self.enter_prep();
				}
				if tab == Tab::Recap && self.tab != tab {
					self.enter_recap();
				}
				let home = tab == Tab::Control && self.tab != tab;
				self.tab = tab;
				if home {
					self.prep.forget_home();
					self.sync_home();
				}
				if tab == Tab::Flowgraph {
					self.pending_fit = true;
				}
			}
			Action::OpenFlowInStudio(idx) => {
				self.open_graph(idx);
			}
			Action::SelectChain(cause) => {
				if self.pinned_cause != Some(cause) {
					self.words.fixing = false;
				}
				self.pinned_cause = Some(cause);
			}
			Action::ChooseFirst(i) => self.first_choice = i,
			Action::StartFirst => self.start_first_purpose(),
			Action::ApplyRemedy => match self.remedy() {
				Some(Remedy::StartApp(id, label)) => {
					self.move_app(id, label, AppMove::Open);
				}
				Some(Remedy::Reload) => {
					self.clear_score();
					self.apply(Action::ReloadEngine);
				}
				Some(Remedy::TestSpeech) => self.apply(Action::TrySpeech),
				Some(Remedy::CheckLinks) => self.fix_link(),
				Some(Remedy::OpenWiring) => {
					self.apply(Action::SelectTab(Tab::Flowgraph));
					self.apply(Action::ShowProblem(0));
				}
				None => {}
			},
			Action::TryReward => {
				if let Some(node_id) = self.entry_nodes.get(&Lane::Reward).cloned() {
					self.run_trial(node_id, TwitchTrialDraft { kind: TwitchTrialKind::ChannelPoints, ..TwitchTrialDraft::default() });
				}
			}
			Action::TrySpeech => {
				// 失敗した読み上げがあれば、同じノードで試す。
				let failed = self.score.faults.get(&Lane::Speech).map(|fault| fault.node_id.clone());
				if let Some(node_id) = failed.or_else(|| self.entry_nodes.get(&Lane::Speech).cloned()) {
					self.pinned_cause = None;
					self.pending_cmds.push(BackendCmd::RunPreflightTts {
						api_port: self.settings.api_port,
						node_id,
						text: self.trial_tts_text.clone(),
					});
				}
			}
			Action::StartEngine => {
				self.pending_cmds.push(BackendCmd::StartEngine { api_port: self.settings.api_port });
			}
			Action::StopEngine => {
				self.pending_cmds.push(BackendCmd::StopEngine);
			}
			Action::TogglePause => {
				self.pending_cmds.push(BackendCmd::TogglePause {
					api_port: self.settings.api_port,
					currently_paused: self.api.paused,
				});
			}
			Action::ToggleVoiceMute => {
				let next = !self.api.voice_muted;
				self.api.voice_muted = next;
				if !self.preview_mode {
					self.pending_cmds.push(BackendCmd::SetVoiceMuted {
						api_port: self.settings.api_port,
						muted: next,
					});
				}
			}
			Action::ReloadEngine => {
				self.pending_cmds.push(BackendCmd::Reload { api_port: self.settings.api_port });
			}
			Action::LaunchSuite => {
				self.pending_cmds.push(BackendCmd::LaunchSuite { api_port: self.settings.api_port });
			}
			Action::LaunchSuiteApp(idx) => {
				let target = match idx {
					0 => self.suite.motion.exe_path.clone(),
					1 => self.suite.avatar.exe_path.clone(),
					3 => self.suite.vet.exe_path.clone(),
					_ => None,
				};
				if idx == 2 {
					self.pending_cmds.push(BackendCmd::StartEngine { api_port: self.settings.api_port });
				} else if let Some(path) = target {
					self.pending_cmds.push(BackendCmd::LaunchSiblingApp(path));
				}
			}
			Action::SelectGraph(idx) => {
				self.open_graph(idx);
			}
			Action::ToggleFlowList => {
				self.flow_list_open = !self.flow_list_open;
				// ほかで足された配線も、一覧に出す。
				if self.flow_list_open && !self.preview_mode {
					self.rescan_flows();
				}
			}
			Action::DismissToast => {
				self.toast = None;
				self.toast_action = None;
			}
			Action::SaveGraph => self.save_active_graph(false),
			Action::NewGraph | Action::CopyGraph => {
				self.flow_list_open = false;
				self.leave(Next::Draft(action == Action::CopyGraph));
			}
			Action::RemoveGraph => {
				self.flow_list_open = false;
				if self.can_remove_graph() {
					self.ask = Some(Ask::Remove);
				}
			}
			Action::Answer(choice) => self.answer(choice),
			Action::ShowProblem(i) => {
				if let Some(problem) = self.flow_problems().get(i).cloned() {
					match self.flow_files.iter().position(|f| f.fq == problem.fq) {
						Some(at) if at != self.selected_graph => self.open_graph(at),
						_ => {}
					}
					if self.flow_full.node(&problem.node).is_some() {
						self.flow_ctrl.select_nodes([self.shown(problem.node)]);
						self.apply(Action::FocusSelection);
					}
				}
			}
			Action::UndoGraph => self.undo_graph(),
			Action::RedoGraph => self.redo_graph(),
			Action::FocusSelection => {
				self.sync_view();
				if let Some(rect) = self.last_canvas_rect {
					self.flow_ctrl.focus_selection(rect, &self.flow_scene);
				}
			}
			Action::ToggleFlowDetail => {
				self.commit_active_field();
				let host = self.flow_ctrl.selected_nodes().first().cloned();
				self.flow_look.detail = !self.flow_look.detail;
				self.rebuild_flow_scene(false);
				self.unfold_crowd(false);
				self.flow_ctrl.clear_selection();
				self.flow_ctrl.select_nodes(host.map(|id| self.shown(id)));
				self.sync_view();
				if let Some(rect) = self.last_canvas_rect {
					self.flow_ctrl.fit_scene(rect, &self.flow_scene);
				}
			}
			Action::RemoveSelectedNode => {
				self.commit_active_field();
				if let Some(cmd) = self.flow_ctrl.on_delete_key() {
					self.apply_flow_commands(vec![cmd]);
				}
			}
			Action::ToggleGridSnap => {
				self.flow_ctrl.toggle_grid_snap();
			}
			Action::ToggleWireRouting => {
				self.flow_ctrl.toggle_wire_routing();
			}
			Action::GroupSelected => {
				let mut ids = self.flow_ctrl.selected_nodes().to_vec();
				if !ids.is_empty() {
					ids.extend(self.flow_folded.iter().filter(|(_, host)| ids.contains(host)).map(|(id, _)| id.clone()).collect::<Vec<_>>());
					if let Some(doc) = &mut self.active_doc {
						if let Some(gid) = doc.add_group("Comment Group", &ids, "#8dd9cd") {
							self.flow_ctrl.select_group(gid);
							self.rebuild_flow_scene(false);
						}
					}
				}
			}
			Action::TriggerSelectedNode => {
				if let Some(nid) = self.flow_ctrl.selected_nodes().first().cloned() {
					self.ignite_pulse_from(&nid);
					if !self.preview_mode {
						self.pending_cmds.push(BackendCmd::TriggerNode {
							api_port: self.settings.api_port,
							instance_id: self.api.instance_id.clone(),
							graph_fq: self.active_doc.as_ref().map(|d| d.fq.clone()).unwrap_or_default(),
							node_id: nid,
						});
					}
				}
			}
			Action::EditProp(idx) => {
				self.commit_active_field();
				let Some(row) = self.selected_props().get(idx).cloned() else { return };
				let node = row.node.clone();
				// 一行の欄では改行を保てない。
				if row.text.contains('\n') {
					self.say(Msg::ToastMultiline);
					return;
				}
				if let Ok(mut ed) = Editor::new(row.text) {
					let _ = ed.key(unuit_ui::Key::Move(unuit_ui::Motion::End), false);
					self.editing_prop = Some((node, row.key));
					self.active_field = Some((FieldId::NodeProp(idx), Field::new(ed, 16_000)));
				}
			}
			// 決まった値の中から、次の物へ替える。
			Action::NextPropValue(idx) => {
				self.commit_active_field();
				let Some(row) = self.selected_props().get(idx).cloned() else { return };
				let node = row.node.clone();
				let next = if row.ty == "bool" {
					(row.text != "true").to_string()
				} else {
					let at = row.choices.iter().position(|c| *c == row.text).map_or(0, |i| i + 1);
					let Some(next) = row.choices.get(at % row.choices.len().max(1)) else { return };
					next.clone()
				};
				self.set_prop(&node, &row.key, &next);
			}
			Action::OpenQuickAdd => self.open_quick_add(),
			Action::CloseQuickAdd => self.close_quick_add(),
			Action::QuickAddInsert(idx) => self.insert_quick_add(idx),
			Action::OpenCmdPalette => self.open_cmd_palette(),
			Action::CloseCmdPalette => self.close_cmd_palette(),
			Action::CmdPaletteSelect(idx) => self.execute_cmd_palette(idx),
			Action::SelectTrialKind(kind) => {
				self.commit_active_field();
				self.trial.kind = kind;
			}
			Action::RunPreflightSubtitle => {
				self.commit_active_field();
				if self.preview_mode {
					self.push_trial_outcome(TrialOutcome {
						title: "OBS 字幕テスト".into(),
						mode: TrialMode::OfflinePreview,
						elapsed_ms: 8,
						summary: "プレビュー環境: 字幕出力テスト要求を確認".into(),
					});
				} else {
					self.pending_cmds.push(BackendCmd::RunPreflightSubtitle {
						api_port: self.settings.api_port,
						text: self.trial_tts_text.clone(),
					});
				}
			}
			Action::SelectProfileTemplate(idx) => {
				self.selected_template = idx.min(PROFILE_TEMPLATES.len().saturating_sub(1));
			}
			Action::CreateProfileFromTemplate => {
				self.commit_active_field();
				let Some(tpl) = PROFILE_TEMPLATES.get(self.selected_template) else { return };
				let label = if self.new_profile_label.trim().is_empty() {
					tpl.label_ja.to_string()
				} else {
					self.new_profile_label.trim().to_string()
				};
				let id = format!("{}-{}", tpl.id, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() % 10000).unwrap_or(1));
				if self.preview_mode {
					self.toast = Some(format!("プレビュー: {} ({}) の作成要求を確認", label, tpl.id));
					self.push_log(LogLevel::Info, format!("Preview create profile: {id} ({})", tpl.id));
				} else {
					self.pending_cmds.push(BackendCmd::CreateProfileFromTemplate {
						api_port: self.settings.api_port,
						id,
						label,
						template_id: tpl.id.to_string(),
					});
				}
			}
			Action::ToggleStage => {
				self.settings.stage_symbols = !self.settings.stage_symbols;
				self.save_settings();
			}
			Action::SetTheme(opt) => {
				self.theme_pref = match opt {
					ThemeOption::System => ThemePreference::System,
					ThemeOption::AnnularEclipse => ThemePreference::AnnularEclipse,
					ThemeOption::MidnightSun => ThemePreference::MidnightSun,
					ThemeOption::LunarEclipse => ThemePreference::LunarEclipse,
				};
				self.settings.theme_mode = self.theme_pref.as_key().to_string();
				self.save_settings();
			}
			Action::SetLocale(idx) => {
				let pref = match idx {
					0 => "system",
					1 => "ja-JP",
					_ => "en-US",
				};
				self.settings.language = pref.to_string();
				self.i18n.set_preference(pref, self.has_ja_font);
				self.relabel();
				self.refresh_flows();
				self.save_settings();
			}
			Action::ToggleTray => {
				self.settings.system_tray_enabled = !self.settings.system_tray_enabled;
				self.save_settings();
			}
			Action::SetOnClose(i) => {
				self.settings.on_close = ON_CLOSE[i.min(2)].into();
				self.settings.system_tray_enabled |= i == 2;
				self.save_settings();
			}
			Action::ToggleAutoStart => {
				self.settings.auto_start_engine = !self.settings.auto_start_engine;
				self.save_settings();
			}
			Action::FocusField(id) => {
				self.commit_active_field();
				let initial = self.field_text(id);
				let limit = match id {
					FieldId::NodeProp(_) => 160,
					FieldId::AiServer => 200,
					FieldId::FlowTitle => 60,
					FieldId::Login(_) => 25,
					FieldId::AiName | FieldId::TrialTtsText => 80,
					FieldId::TrialName => 40,
					FieldId::WordSurface | FieldId::WordReading => 60,
					FieldId::TrialViewers => 8,
					FieldId::TrialRewardTitle => 60,
					FieldId::TrialMessage => 120,
					FieldId::NewProfileLabel => 48,
					FieldId::LogSearch => 60,
					FieldId::StageColor(_) => 7,
					FieldId::Prep(PrepField::Name) => 40,
					FieldId::Prep(PrepField::Title) => 140,
					FieldId::Prep(PrepField::Category) => 80,
					FieldId::Prep(PrepField::Tags) => 280,
					FieldId::Prep(PrepField::RewardTitle) => 45,
					FieldId::Prep(PrepField::RewardCost) => 10,
					FieldId::Prep(PrepField::RewardPrompt) => 200,
				};
				if let Ok(mut ed) = Editor::new(initial) {
					let _ = ed.key(unuit_ui::Key::Move(unuit_ui::Motion::End), false);
					self.active_field = Some((id, Field::new(ed, limit)));
				}
			}
			Action::SetLogFilter(f) => self.log_filter = f,
			Action::ClearLogs => self.logs.clear(),
			Action::ExportLogs => self.pending_export_logs = true,
			Action::OpenProfileFolder => {
				if let Some(dir) = &self.profile_dir {
					self.pending_cmds.push(BackendCmd::OpenPath(dir.clone()));
				}
			}
			Action::CheckUpdates => self.pending_cmds.push(BackendCmd::CheckUpdates),
			// 残りは `apply_page` が受け持つ。
			_ => {}
		}
	}

	pub fn tr(&self, msg: Msg) -> &str {
		self.i18n.tr(msg)
	}

	pub fn tab_index(tab: Tab) -> usize {
		match tab {
			Tab::Control => 0,
			Tab::Features => 1,
			Tab::Flowgraph => 2,
			Tab::Connect => 3,
			Tab::System => 4,
			Tab::Prepare => 5,
			Tab::Recap => 6,
		}
	}

	pub fn current_scroll(&self) -> f32 {
		self.tab_scroll[Self::tab_index(self.tab)]
	}

	pub fn set_current_scroll(&mut self, value: f32) {
		self.tab_scroll[Self::tab_index(self.tab)] = value;
	}

	pub fn persist_window_placement(&mut self, pos: Option<(i32, i32)>, size: (u32, u32)) {
		if self.preview_mode || size.0 < 980 || size.1 < 640 {
			return;
		}
		self.settings.window_w = Some(size.0);
		self.settings.window_h = Some(size.1);
		if let Some((x, y)) = pos {
			if x > -10000 && y > -10000 && x < 20000 && y < 20000 {
				self.settings.window_x = Some(x);
				self.settings.window_y = Some(y);
			}
		}
		self.save_settings();
	}
}

/// 画面見本の「いま」。見本の出来事はこの時刻から逆算して置く。
const SAMPLE_NOW: f64 = 1_798_000_000.0;

#[cfg(test)]
mod wiring_tests {
	use super::*;

	/// 値2つ、記録1つ、字幕と AI。2つの値の片方は、両方で使う。
	const FLOW: &str = r#"[meta]
title = "x"
[[nodes]]
id = "chat"
feature = "flowgraph.ingress.twitch"
position = [0, 0]
[[nodes]]
id = "where"
feature = "flowgraph.literal.string"
position = [0, 400]
properties = { value = "effect" }
[[nodes]]
id = "both"
feature = "flowgraph.literal.string"
position = [0, 500]
properties = { value = "hello" }
[[nodes]]
id = "show"
feature = "flowgraph.bos.output"
position = [40, 20]
[[nodes]]
id = "tell"
feature = "flowgraph.ai.observe"
position = [900, 0]
[[nodes]]
id = "note"
feature = "flowgraph.util.log"
position = [900, 400]
[[edges]]
from = "chat:exec_out"
to = "show:exec_in"
[[edges]]
from = "where:value"
to = "show:destination"
[[edges]]
from = "both:value"
to = "show:content"
[[edges]]
from = "both:value"
to = "tell:content"
[[edges]]
from = "show:on_success"
to = "tell:exec_in"
[[edges]]
from = "show:on_error"
to = "note:exec_in"
"#;

	fn open(raw: &str) -> AppState {
		let mut s = AppState::preview_sample(Tab::Flowgraph, ThemePreference::AnnularEclipse, "ja-JP");
		s.show_doc(LocalFlowDoc::parse("x", PathBuf::new(), raw).unwrap(), 0, false);
		s
	}

	fn ids(s: &AppState) -> Vec<&str> {
		let mut ids: Vec<&str> = s.flow_scene.nodes.iter().map(|n| n.id.as_str()).collect();
		ids.sort_unstable();
		ids
	}

	#[test]
	fn node_titles_follow_startup_preview_switch_and_catalog_refresh() {
		for (lang, title, other, index) in [("en-US", "BOS Output", "字幕を出す", 1), ("ja-JP", "字幕を出す", "BOS Output", 2)] {
			let mut startup = AppState::with_settings(true, UiSettings { language: lang.into(), ..Default::default() });
			startup.tab = Tab::Flowgraph;
			let preview = AppState::preview_sample(Tab::Flowgraph, ThemePreference::AnnularEclipse, lang);
			for mut s in [startup, preview] {
				s.show_doc(LocalFlowDoc::parse("x", PathBuf::new(), FLOW).unwrap(), 0, false);
				assert_eq!(s.flow_scene.node("show").unwrap().title, title);
				// Exercise the regular language action without persisting test preferences.
				s.preview_mode = true;
				s.apply(Action::SetLocale(index));
				assert_eq!(s.flow_scene.node("show").unwrap().title, other);
				s.handle_backend_event(AppEvent::CatalogUpdate(bundled_catalog()));
				assert_eq!(s.flow_scene.node("show").unwrap().title, other);
			}
		}
	}

	/// 配線の中を探すと、選んだノードへ移る。記録は、言葉のある行だけになる。
	#[test]
	fn find_looks_at_what_is_on_screen() {
		let mut s = open(FLOW);
		let node = s.flow_scene.nodes.last().unwrap().clone();
		s.find_here();
		assert_eq!(s.cmd_palette_items().len(), s.flow_full.nodes.len());
		s.cmd_palette_field = new_field(&node.id.to_uppercase());
		let at = s.cmd_palette_items().iter().position(|item| item.0 == node.title).unwrap();
		s.execute_cmd_palette(at);
		assert_eq!(s.flow_ctrl.selected_nodes(), std::slice::from_ref(&node.id));
		assert!(!s.cmd_palette_open);

		(s.tab, s.pref) = (Tab::System, Pref::Records);
		s.find_here();
		assert!(!s.cmd_palette_open && s.log_matches("obs"));
		s.active_field = new_field("OBS").map(|field| (FieldId::LogSearch, field));
		assert!(s.log_matches("obs につながりました") && !s.log_matches("Twitch"));
		s.tab = Tab::Control;
		s.find_here();
		assert!(s.cmd_palette_open && !s.cmd_palette_here);
	}

	#[test]
	fn logs_during_a_stream_stay_available_without_repainting_the_timeline() {
		let mut s = AppState::preview_sample(Tab::Control, ThemePreference::AnnularEclipse, "ja-JP");
		let log = |i: usize| AppEvent::Log(LogLine { level: LogLevel::Info, text: i.to_string() });
		for i in 0..440 {
			assert!(!s.handle_backend_event(log(i)));
		}
		assert_eq!(s.logs.len(), 400);
		assert_eq!(s.logs[0].text, "40");
		assert_eq!(s.logs.last().unwrap().text, "439");
		assert!(s.handle_backend_event(AppEvent::Events(score::sample_rows(SAMPLE_NOW, false), true)));
		s.tab = Tab::System;
		s.pref = Pref::Records;
		s.log_filter = LogFilter::Notable;
		assert!(!s.handle_backend_event(log(440)));
		s.log_filter = LogFilter::All;
		assert!(s.handle_backend_event(log(441)));
	}

	#[test]
	fn values_and_records_fold_into_the_nodes_that_use_them() {
		let mut s = open(FLOW);
		assert_eq!(ids(&s), ["chat", "show", "tell"]);
		assert_eq!(s.flow_scene.node("show").unwrap().title, "字幕を出す", "named before the engine starts");
		let show = s.flow_scene.node("show").unwrap();
		let badge = |ports: &[unuit_flow::FlowPort], name: &str| ports.iter().find(|p| p.name == name).and_then(|p| p.badge.clone());
		assert_eq!((badge(&show.inputs, "destination").as_deref(), badge(&show.inputs, "content").as_deref()), (Some("effect"), Some("hello")));
		assert_eq!(badge(&show.outputs, "on_error").as_deref(), Some("記録"));
		assert!(!show.inputs.iter().any(|p| p.name == "is_final"), "unused pins stay out of the way");
		// 選ぶと残りの口も出るが、つながっている行は動かない。
		let before: Vec<String> = show.inputs.iter().map(|p| p.name.clone()).collect();
		s.flow_ctrl.select_nodes(["show"]);
		s.sync_view();
		let show = s.flow_scene.node("show").unwrap();
		assert!(show.inputs.len() > before.len() && show.inputs.iter().zip(&before).all(|(p, was)| &p.name == was));
		// 畳んだ値も、使う側から変えられる。
		let at = s.selected_props().iter().position(|r| r.node == "where").unwrap();
		s.apply(Action::EditProp(at));
		s.active_field = new_field("other").map(|f| (FieldId::NodeProp(at), f));
		s.commit_active_field();
		assert!(s.active_doc.as_ref().unwrap().render_toml().contains("value = \"other\""));
		s.apply(Action::ToggleFlowDetail);
		assert_eq!(s.flow_scene.nodes.len(), 6);
	}

	#[test]
	fn a_crowded_wiring_opens_readable_and_is_written_only_when_moved() {
		let mut s = open(FLOW);
		assert!(s.flow_places.is_some() && !wiring::crowded(&s.flow_scene));
		assert!(!s.active_doc.as_ref().unwrap().is_dirty());
		let at = |s: &AppState, id: &str| s.flow_scene.node(id).unwrap().pos;
		let (chat, show) = (at(&s, "chat"), at(&s, "show"));
		s.apply_flow_commands(vec![FlowCommand::CommitNodeMoves(vec![("show".into(), [show[0], show[1] + 200.0])])]);
		// 見えていたとおりに書く。畳んだ値も付いて動く。
		assert_eq!((at(&s, "chat"), at(&s, "show")), (chat, [show[0], show[1] + 200.0]));
		assert_eq!(s.flow_full.node("where").unwrap().pos, [show[0] - 40.0, show[1] + 580.0]);
		s.undo_graph();
		assert_eq!((at(&s, "chat"), at(&s, "show")), (chat, show));
		assert!(!s.active_doc.as_ref().unwrap().is_dirty());
	}

	#[test]
	fn removing_a_node_takes_only_the_values_nobody_else_uses() {
		let mut s = open(FLOW);
		s.flow_ctrl.select_nodes(["show"]);
		s.apply(Action::RemoveSelectedNode);
		assert_eq!(s.flow_full.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["chat", "both", "tell"]);
		s.undo_graph();
		assert_eq!(s.flow_full.nodes.len(), 6);
	}

	/// 同梱の配線は、どれも並べ直せば重ならず、線も失わない。
	#[test]
	fn every_shipped_wiring_can_be_laid_out_without_overlap() {
		let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../flowgraph.example")];
		let mut seen = 0;
		while let Some(dir) = dirs.pop() {
			for path in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
				if path.is_dir() {
					dirs.push(path);
				} else if path.to_string_lossy().ends_with(".flowgraph.toml") {
					let mut s = open(&std::fs::read_to_string(&path).unwrap());
					for detail in [false, true] {
						s.flow_look.detail = detail;
						s.rebuild_flow_scene(true);
						assert!(!wiring::crowded(&s.flow_scene), "{} {detail}", path.display());
						let boxes = s.flow_scene.nodes.iter().map(|n| (n.pos, unuit_flow::estimate_node_size(n)));
						let around = wiring::Around { cards: boxes.map(|(p, z)| [p[0], p[1], p[0] + z[0], p[1] + z[1]]).collect(), titles: Vec::new() };
						for e in &s.flow_scene.edges {
							let end = |id: &str, side, port: &str| unuit_flow::port_world_pos(s.flow_scene.node(id).unwrap(), side, port).unwrap();
							let (a, b) = (end(&e.from_node, PortSide::Output, &e.from_port), end(&e.to_node, PortSide::Input, &e.to_port));
							for ortho in [false, true] {
								assert!(!around.blocks(&around.wire(a, b, 1.0, 0.5, ortho)), "{} {detail} {}", path.display(), e.id);
							}
						}
						assert!(s.flow_full.nodes.iter().all(|n| s.flow_scene.node(s.flow_folded.get(&n.id).unwrap_or(&n.id)).is_some()), "{}", path.display());
					}
					seen += 1;
				}
			}
		}
		assert!(seen > 10);
	}
}
