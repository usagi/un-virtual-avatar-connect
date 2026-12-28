//! Purpose Library (Recipes), Safe Pre-Stream Twitch Trial payloads, Profile Templates,
//! and Global `Ctrl+K` Intent Search for U.N. Connect 2.2.0.
//!
//! Strictly adheres to the Flowgraph language specification: recipes are standard
//! `.flowgraph.toml` files installed non-destructively (never overwriting existing graphs).

use crate::flowgraph::FlowFileEntry;
use crate::recap::RecapAct;
use crate::prep::{Pick, PrepAct};
use crate::stage::StageAct;
use crate::state::{Action, Can, Partner, Pref, Tab};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TwitchTrialKind {
	Raid,
	Follow,
	ChannelPoints,
}

impl TwitchTrialKind {
	pub fn event_type(self) -> &'static str {
		match self {
			Self::Raid => "channel.raid",
			Self::Follow => "channel.follow",
			Self::ChannelPoints => "channel.channel_points_custom_reward_redemption.add",
		}
	}

	pub fn label_ja(self) -> &'static str {
		match self {
			Self::Raid => "レイド",
			Self::Follow => "フォロー",
			Self::ChannelPoints => "チャネルポイント",
		}
	}

	pub fn label_en(self) -> &'static str {
		match self {
			Self::Raid => "Raid",
			Self::Follow => "Follow",
			Self::ChannelPoints => "Channel Points",
		}
	}
}

#[derive(Clone, Debug)]
pub struct TwitchTrialDraft {
	pub kind: TwitchTrialKind,
	pub actor_login: String,
	pub actor_name: String,
	pub broadcaster_login: String,
	pub viewers: u32,
	pub reward_id: String,
	pub reward_title: String,
	pub cost: u32,
	pub text: String,
}

impl Default for TwitchTrialDraft {
	fn default() -> Self {
		Self {
			kind: TwitchTrialKind::ChannelPoints,
			actor_login: "usagi_viewer".into(),
			actor_name: "うさぎリスナー".into(),
			broadcaster_login: "my_channel".into(),
			viewers: 24,
			reward_id: String::new(),
			reward_title: "ポーズ変更".into(),
			cost: 500,
			text: "配信テスト中です！".into(),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialMode {
	LiveApi,
	OfflinePreview,
	Error,
}

#[derive(Clone, Debug)]
pub struct TrialOutcome {
	pub title: String,
	pub mode: TrialMode,
	pub elapsed_ms: u64,
	pub summary: String,
}

pub struct RecipeEntry {
	pub id: &'static str,
	pub title_ja: &'static str,
	pub title_en: &'static str,
	pub desc_ja: &'static str,
	pub desc_en: &'static str,
	pub requires: &'static [&'static str],
	pub target_fq: &'static str,
	pub toml_source: &'static str,
}

pub const RECIPES: &[RecipeEntry] = &[
	RecipeEntry {
		id: "twitch-notices",
		title_ja: "配信イベントを知らせる",
		title_en: "Stream Event Notices",
		desc_ja: "フォローやサブスク、ビッツ、レイド、報酬の交換を配信画面とチャットでお知らせします。",
		desc_en: "Announces follows, subs, bits, raids and rewards on stream and in chat.",
		requires: &["Twitch", "OBS"],
		target_fq: "features/twitch-notices/main",
		toml_source: include_str!("../../../flowgraph.example/twitch-event-notices/main.flowgraph.toml"),
	},
	RecipeEntry {
		id: "random-clip",
		title_ja: "クリップで紹介する",
		title_en: "Random Clip Showcase",
		desc_ja: "視聴者のアクションなどに合わせて、おすすめのクリップをOBSに表示します。",
		desc_en: "Pick a highlighted Twitch clip on demand and showcase it inside OBS.",
		requires: &["Twitch", "OBS"],
		target_fq: "features/random-clip/main",
		toml_source: include_str!("../../../flowgraph.example/twitch-random-clip/main.flowgraph.toml"),
	},
	RecipeEntry {
		id: "channel-point-avatar",
		title_ja: "報酬でアバターを動かす",
		title_en: "Channel Points → Avatar",
		desc_ja: "視聴者が報酬を交換すると、U.N. Avatar のアバターが指定した動きをします。",
		desc_en: "When channel points are spent, U.N. Avatar performs the gesture you pick.",
		requires: &["Twitch", "UNA"],
		target_fq: "features/channel-point-avatar/main",
		toml_source: include_str!("../recipes/reward-avatar.flowgraph.toml"),
	},
	RecipeEntry {
		id: "chat-echo",
		title_ja: "コメント読み上げ（基本）",
		title_en: "Basic Chat TTS Reader",
		desc_ja: "OS標準の音声でコメントを読み上げ、OBSに字幕を表示します。追加のアプリは不要です。",
		desc_en: "Turns Twitch chat into OBS subtitles and your system voice. No extra apps needed.",
		requires: &["Twitch", "OBS"],
		target_fq: "features/chat-echo/main",
		toml_source: include_str!("../recipes/chat-speech.flowgraph.toml"),
	},
	RecipeEntry {
		id: "ai-hears-chat",
		title_ja: "AIがチャットを読む",
		title_en: "AI reads your chat",
		desc_ja: "コメントをAIに送ります。返答を読み上げたり字幕で表示したりするには「AI共演者の字幕・音声」も追加してください。",
		desc_en: "Passes incoming comments to the AI. Add “AI Companion Subtitles & TTS” to hear its replies.",
		requires: &["AI", "Twitch"],
		target_fq: "features/ai-hears-chat/main",
		toml_source: include_str!("../recipes/ai-hears-chat.flowgraph.toml"),
	},
	RecipeEntry {
		id: "ai-hears-voice",
		title_ja: "AIに声で話しかける",
		title_en: "Talk to the AI",
		desc_ja: "話した内容を文字にしてAIに送ります。初回は音声認識モデル（約48 MB）をダウンロードします。返答の読み上げや字幕表示には「AI共演者の字幕・音声」も必要です。",
		desc_en: "Turns your microphone into text for the AI. Downloads the listening model (about 40 MB) once. Add “AI Companion Subtitles & TTS” to hear its replies.",
		requires: &["AI", "Mic"],
		target_fq: "features/ai-hears-voice/main",
		toml_source: include_str!("../recipes/ai-hears-voice.flowgraph.toml"),
	},
	RecipeEntry {
		id: "assistant-output",
		title_ja: "AI共演者の字幕・音声",
		title_en: "AI Companion Subtitles & TTS",
		desc_ja: "AIの返答を読み上げ、OBSに字幕を表示します。アバターの口の動きも音声に合わせます。",
		desc_en: "Route AI companion dialogue to OBS subtitles and TTS with synchronized timing.",
		requires: &["AI", "OBS", "TTS"],
		target_fq: "assistant-output",
		toml_source: include_str!("../../../profile.template/streaming-companion/assistant-output.flowgraph.toml"),
	},
	RecipeEntry {
		id: "counter-automation",
		title_ja: "カウンターによる自動化",
		title_en: "Counter Automation",
		desc_ja: "イベントの回数を記録して、回数に応じた処理に使えます。",
		desc_en: "Stateful counter template for local automation. Works without external accounts.",
		requires: &["Local"],
		target_fq: "features/counter/main",
		toml_source: include_str!("../../../gui/src/lib/flowgraph/templates/counter.flowgraph.toml"),
	},
];

pub fn find_installed_graph_index(recipe: &RecipeEntry, files: &[FlowFileEntry]) -> Option<usize> {
	let target_tail = recipe.target_fq.rsplit('/').next().unwrap_or(recipe.target_fq);
	files.iter().position(|f| {
		f.fq == recipe.target_fq
			|| f.fq.ends_with(recipe.target_fq)
			|| f.fq.split('/').any(|part| part == recipe.id)
			|| (target_tail != "main" && f.fq.rsplit('/').next() == Some(target_tail))
	})
}

/// Non-destructively writes a recipe `.flowgraph.toml` into `flow_root`.
/// Never overwrites an existing user file.
pub fn install_text_into_dir(flow_root: &Path, target_fq: &str, source: &str) -> Result<PathBuf, String> {
	let dest = flow_root.join(format!("{target_fq}.flowgraph.toml"));
	if dest.exists() {
		return Err(format!("既に存在するため上書きしませんでした: {}", dest.display()));
	}
	if let Some(parent) = dest.parent() {
		std::fs::create_dir_all(parent).map_err(|e| format!("フォルダ作成に失敗: {e}"))?;
	}
	std::fs::write(&dest, source).map_err(|e| format!("ファイル書込に失敗: {e}"))?;
	Ok(dest)
}

pub fn is_valid_twitch_login(s: &str) -> bool {
	let len = s.len();
	(1..=25).contains(&len) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Exact Rust port of `gui/src/lib/flowgraph/twitchTrial.ts::trialInputs`.
pub fn build_trial_inputs(draft: &TwitchTrialDraft, ingress_node_id: &str) -> Result<serde_json::Value, String> {
	if !is_valid_twitch_login(&draft.actor_login) {
		return Err("ユーザーIDは半角英数字と _ のみ（1〜25文字）で指定してください。".into());
	}
	if !is_valid_twitch_login(&draft.broadcaster_login) {
		return Err("配信者IDは半角英数字と _ のみ（1〜25文字）で指定してください。".into());
	}
	if draft.actor_name.trim().is_empty() {
		return Err("表示名を入力してください。".into());
	}
	if draft.kind == TwitchTrialKind::Raid && draft.viewers < 1 {
		return Err("Raid 人数は 1 以上の整数にしてください。".into());
	}
	if draft.kind == TwitchTrialKind::ChannelPoints
		&& (draft.reward_id.trim().is_empty() || draft.reward_title.trim().is_empty())
	{
		return Err("報酬IDと報酬名を入力してください。".into());
	}

	let now = "2026-12-23T00:00:00Z";
	// 同じ番号の出来事は1度しか扱われない。続けて試せるよう、毎回変える。
	let msg_id = format!("sim-{}-{}", draft.kind.event_type().replace('.', "_"), jiff::Timestamp::now().as_nanosecond());
	let actor_id = "90000001";
	let broadcaster_id = "90000002";

	let payload = match draft.kind {
		TwitchTrialKind::Raid => serde_json::json!({
			"from_broadcaster_user_id": actor_id,
			"from_broadcaster_user_login": draft.actor_login,
			"from_broadcaster_user_name": draft.actor_name,
			"to_broadcaster_user_id": broadcaster_id,
			"to_broadcaster_user_login": draft.broadcaster_login,
			"to_broadcaster_user_name": draft.broadcaster_login,
			"viewers": draft.viewers,
		}),
		TwitchTrialKind::Follow => serde_json::json!({
			"user_id": actor_id,
			"user_login": draft.actor_login,
			"user_name": draft.actor_name,
			"broadcaster_user_id": broadcaster_id,
			"broadcaster_user_login": draft.broadcaster_login,
			"broadcaster_user_name": draft.broadcaster_login,
			"followed_at": now,
		}),
		TwitchTrialKind::ChannelPoints => serde_json::json!({
			"user_id": actor_id,
			"user_login": draft.actor_login,
			"user_name": draft.actor_name,
			"broadcaster_user_id": broadcaster_id,
			"broadcaster_user_login": draft.broadcaster_login,
			"broadcaster_user_name": draft.broadcaster_login,
			"id": msg_id,
			"user_input": draft.text,
			"status": "unfulfilled",
			"redeemed_at": now,
			"reward": {
				"id": draft.reward_id,
				"title": draft.reward_title,
				"cost": draft.cost,
				"prompt": "",
			}
		}),
	};

	let sub_version = if draft.kind == TwitchTrialKind::Follow { "2" } else { "1" };
	Ok(serde_json::json!({
		"__event_type__": draft.kind.event_type(),
		"__actor_name__": draft.actor_name,
		"__actor_login__": draft.actor_login,
		"__broadcaster_login__": draft.broadcaster_login,
		"__payload__": payload,
		"__meta__": {
			"broadcaster_login": draft.broadcaster_login,
			"broadcaster_id": broadcaster_id,
			"ingress_node_id": ingress_node_id,
			"event_type": draft.kind.event_type(),
			"sub_version": sub_version,
			"message_id": msg_id,
			"message_timestamp": now,
			"simulated": true,
		}
	}))
}

pub struct ProfileTemplateSpec {
	pub id: &'static str,
	pub label_ja: &'static str,
	pub label_en: &'static str,
	pub desc_ja: &'static str,
	pub desc_en: &'static str,
}

pub const PROFILE_TEMPLATES: &[ProfileTemplateSpec] = &[
	ProfileTemplateSpec {
		id: "streaming-companion",
		label_ja: "配信AIと始める",
		label_en: "Streaming Companion",
		desc_ja: "AIとの会話、字幕、読み上げ、アバターの反応をまとめて設定します。",
		desc_en: "Prepared setup for AI conversation, subtitles, TTS, and avatar reactions.",
	},
	ProfileTemplateSpec {
		id: "streaming-tools",
		label_ja: "Twitch配信支援（AIなし）",
		label_en: "Twitch Tools (No AI)",
		desc_ja: "AIを使わずに、チャネルポイントの通知やクリップの紹介を自動化します。",
		desc_en: "Stream automation such as notices and clips without requiring any AI API.",
	},
	ProfileTemplateSpec {
		id: "desktop-assistant",
		label_ja: "デスクトップAI",
		label_en: "Desktop AI",
		desc_ja: "会話と音声出力だけを設定します。",
		desc_en: "Lightweight desktop conversation and voice output setup.",
	},
	ProfileTemplateSpec {
		id: "automation",
		label_ja: "データ連携・自動化",
		label_en: "Automation & Data",
		desc_ja: "入力を受け取り、状態を保存して外部処理につなぐフローを作成します。",
		desc_en: "Build stateful data flows and triggers in Flowgraph Studio.",
	},
	ProfileTemplateSpec {
		id: "blank",
		label_ja: "空から作る",
		label_en: "Blank Workspace",
		desc_ja: "フローのない空のワークスペースを作成します。",
		desc_en: "Create an empty workspace with no pre-installed graphs.",
	},
];

#[derive(Clone, Copy, Debug)]
pub enum SearchTarget {
	Do(Action),
	/// 足す画面を開く。すでに入っていれば、入っている方を開く。
	Recipe(&'static str),
}

pub struct FeatureSearchEntry {
	#[cfg_attr(not(test), allow(dead_code))]
	pub id: &'static str,
	pub label_ja: &'static str,
	pub label_en: &'static str,
	pub area_ja: &'static str,
	pub area_en: &'static str,
	pub keywords: &'static str,
	pub target: SearchTarget,
}

/// 検索で開くレシピが、いま指す場所。
pub fn recipe_place(id: &str, files: &[FlowFileEntry]) -> Option<Can> {
	let index = RECIPES.iter().position(|r| r.id == id)?;
	Some(find_installed_graph_index(&RECIPES[index], files).map_or(Can::Recipe(index), Can::Flow))
}

pub const SEARCH_CATALOG: &[FeatureSearchEntry] = &[
	FeatureSearchEntry {
		id: "prep",
		label_ja: "配信のプリセットを選ぶ",
		label_en: "Get ready to stream",
		area_ja: "配信準備",
		area_en: "Setups",
		keywords: "配信の支度を選ぶ 支度 準備 題名 タイトル カテゴリー ゲーム タグ 場面 シーン setup title category tags scene game prepare",
		target: SearchTarget::Do(Action::SelectTab(Tab::Prepare)),
	},
	FeatureSearchEntry {
		id: "recap",
		label_ja: "前の配信を見返す",
		label_en: "Look back on a past stream",
		area_ja: "振り返り",
		area_en: "Look back",
		keywords: "振り返り 見返す 盛り上がり クリップ 切り抜き 録画 時刻 動画 アーカイブ recap highlight clip vod review",
		target: SearchTarget::Do(Action::SelectTab(Tab::Recap)),
	},
	FeatureSearchEntry {
		id: "recap-mark",
		label_ja: "今の位置にマーカーを追加",
		label_en: "Mark this moment",
		area_ja: "振り返り",
		area_en: "Look back",
		keywords: "いまに印を付ける 印 マーク マーカー 切り抜き 目印 mark marker bookmark highlight",
		target: SearchTarget::Do(Action::Recap(RecapAct::Mark)),
	},
	FeatureSearchEntry {
		id: "rewards-make",
		label_ja: "報酬の作成・ポイント変更",
		label_en: "Make rewards and change prices",
		area_ja: "配信準備",
		area_en: "Setups",
		keywords: "報酬を作る・値段を変える 支度 報酬 チャンネルポイント チャネポ 値段 一時停止 作成 reward channel points cost pause create",
		target: SearchTarget::Do(Action::Prep(PrepAct::Open(Pick::Rewards))),
	},
	FeatureSearchEntry {
		id: "flows-installed",
		label_ja: "登録済みのフローを表示",
		label_en: "See installed flows",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "いま入っている仕組みを見る 仕組み 一覧 稼働中 きっかけ 結果 flows installed list",
		target: SearchTarget::Do(Action::SelectTab(Tab::Features)),
	},
	FeatureSearchEntry {
		id: "add-chat",
		label_ja: "チャットの読み上げを追加",
		label_en: "Read chat aloud",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "チャットの読み上げを足す AIなし 読み上げ チャット コメント tts 追加 レシピ recipe",
		target: SearchTarget::Recipe("chat-echo"),
	},
	FeatureSearchEntry {
		id: "add-notices",
		label_ja: "フォローやレイドを知らせる",
		label_en: "Announce follows and raids",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "AIなし 通知 フォロー レイド raid follow twitch 追加 レシピ recipe",
		target: SearchTarget::Recipe("twitch-notices"),
	},
	FeatureSearchEntry {
		id: "add-clip",
		label_ja: "クリップを紹介する",
		label_en: "Showcase clips",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "AIなし クリップ clip twitch 追加 レシピ recipe",
		target: SearchTarget::Recipe("random-clip"),
	},
	FeatureSearchEntry {
		id: "add-reward",
		label_ja: "報酬でアバターを動かす",
		label_en: "Move your avatar with rewards",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "AIなし チャネポ チャネルポイント 報酬 reward アバター 身ぶり 追加 レシピ recipe",
		target: SearchTarget::Recipe("channel-point-avatar"),
	},
	FeatureSearchEntry {
		id: "trial",
		label_ja: "フォローや報酬のテスト",
		label_en: "Try a follow or a reward",
		area_ja: "できること",
		area_en: "What it can do",
		keywords: "フォローや報酬を試しに起こす 試運転 テスト レイド raid フォロー チャネポ 模擬 test trial preflight 動作確認",
		target: SearchTarget::Do(Action::SelectTab(Tab::Features)),
	},
	FeatureSearchEntry {
		id: "studio",
		label_ja: "フローを編集",
		label_en: "Edit the wiring",
		area_ja: "フロー編集",
		area_en: "Wiring",
		keywords: "配線を編集する flowgraph studio ノード 配線 グループ toml 編集 プログラム",
		target: SearchTarget::Do(Action::SelectTab(Tab::Flowgraph)),
	},
	FeatureSearchEntry {
		id: "quick-add",
		label_ja: "フローにノードを追加",
		label_en: "Add a node",
		area_ja: "フロー編集",
		area_en: "Wiring",
		keywords: "配線にノードを足す 配線 ノード 追加 add node quick flowgraph",
		target: SearchTarget::Do(Action::OpenQuickAdd),
	},
	FeatureSearchEntry {
		id: "twitch",
		label_ja: "Twitchのアカウントとログイン",
		label_en: "Twitch accounts and sign-in",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "Twitch の名前と認可 つなぐ相手 twitch 認可 認証 ログイン 配信者 oauth eventsub",
		target: SearchTarget::Do(Action::SelectPartner(Partner::Twitch)),
	},
	FeatureSearchEntry {
		id: "ai",
		label_ja: "AIの名前・性格・APIキー",
		label_en: "AI name, role and key",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "AI の名前・性格・鍵 つなぐ相手 ai 共演者 openai gemini claude grok api キー 鍵 モデル 性格 役割 口数",
		target: SearchTarget::Do(Action::SelectPartner(Partner::Ai)),
	},
	FeatureSearchEntry {
		id: "mic",
		label_ja: "マイクで話しかける",
		label_en: "Talk with your microphone",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "つなぐ相手 マイク 声 音声認識 音声入力 聞き取り 文字起こし vosk microphone mic voice speech recognition",
		target: SearchTarget::Do(Action::SelectPartner(Partner::Mic)),
	},
	FeatureSearchEntry {
		id: "speech",
		label_ja: "読み上げテスト",
		label_en: "Test the voice",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "声を試す つなぐ相手 読み上げ 声 音声 tts coeiroink voicevox voicepeak テスト",
		target: SearchTarget::Do(Action::SelectPartner(Partner::Speech)),
	},
	FeatureSearchEntry {
		id: "words",
		label_ja: "読み方をすぐ直す",
		label_en: "Fix how a word is read",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "つなぐ相手 辞書 読み 読みをすぐ追加 言葉 単語 登録 発音 まちがい dictionary glossary reading word",
		target: SearchTarget::Do(Action::OpenWords),
	},
	FeatureSearchEntry {
		id: "obs",
		label_ja: "OBS に字幕とお知らせを出す",
		label_en: "Show subtitles and alerts in OBS",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "つなぐ相手 obs 字幕 お知らせ 通知 アラート 見た目 ブラウザソース browser source alert テンプレート url",
		target: SearchTarget::Do(Action::SelectPartner(Partner::Obs)),
	},
	FeatureSearchEntry {
		id: "stage-confetti",
		label_ja: "紙吹雪を出す",
		label_en: "Throw confetti",
		area_ja: "配信の画面",
		area_en: "On stream",
		keywords: "演出 エフェクト お祝い confetti effect",
		target: SearchTarget::Do(Action::Stage(StageAct::Effect(0))),
	},
	FeatureSearchEntry {
		id: "stage-flash",
		label_ja: "画面を光らせる",
		label_en: "Flash the screen",
		area_ja: "配信の画面",
		area_en: "On stream",
		keywords: "演出 フラッシュ 点滅 flash effect",
		target: SearchTarget::Do(Action::Stage(StageAct::Effect(1))),
	},
	FeatureSearchEntry {
		id: "stage-frame",
		label_ja: "光の枠を出す",
		label_en: "Show the glowing frame",
		area_ja: "配信の画面",
		area_en: "On stream",
		keywords: "演出 枠 フレーム frame glow effect",
		target: SearchTarget::Do(Action::Stage(StageAct::Effect(2))),
	},
	FeatureSearchEntry {
		id: "stage-again",
		label_ja: "通知を再表示",
		label_en: "Show the last alert again",
		area_ja: "配信の画面",
		area_en: "On stream",
		keywords: "お知らせをもう一度出す 再生 リプレイ 見のがした replay alert again",
		target: SearchTarget::Do(Action::Stage(StageAct::Again)),
	},
	FeatureSearchEntry {
		id: "stage-stop",
		label_ja: "通知を停止",
		label_en: "Stop alerts now",
		area_ja: "配信の画面",
		area_en: "On stream",
		keywords: "お知らせをいま止める 消す 止める 中止 stop clear alert",
		target: SearchTarget::Do(Action::Stage(StageAct::Stop)),
	},
	FeatureSearchEntry {
		id: "prep",
		label_ja: "プリセットを選択",
		label_en: "Choose a setup",
		area_ja: "配信準備",
		area_en: "Setups",
		keywords: "支度を選ぶ 支度 モード 切り替え 切替 本番 日常 待機 run_with 起動 mode preset scene",
		target: SearchTarget::Do(Action::Prep(PrepAct::Now)),
	},
	FeatureSearchEntry {
		id: "tidy",
		label_ja: "配信前の状態に戻す",
		label_en: "Tidy up after a stream",
		area_ja: "配信準備",
		area_en: "Setups",
		keywords: "配信の後に片付ける 支度 モード 日常 戻す 終わる 終了 閉じる アプリ obs close quit restore mode",
		target: SearchTarget::Do(Action::Prep(PrepAct::Open(Pick::Tidy))),
	},
	FeatureSearchEntry {
		id: "suite-launch",
		label_ja: "U.N. Motion と U.N. Avatar をまとめて起動",
		label_en: "Start U.N. Motion and U.N. Avatar",
		area_ja: "接続先",
		area_en: "Connections",
		keywords: "つなぐ相手 suite 一括起動 un-motion un-avatar launch",
		target: SearchTarget::Do(Action::LaunchSuite),
	},
	FeatureSearchEntry {
		id: "theme",
		label_ja: "テーマと言語",
		label_en: "Theme and language",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "テーマ 金環蝕 白夜 月蝕 言語 日本語 英語 theme language",
		target: SearchTarget::Do(Action::SelectPref(Pref::Look)),
	},
	FeatureSearchEntry {
		id: "start",
		label_ja: "起動と常駐、更新の確認",
		label_en: "Start-up, tray and updates",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "起動 自動 常駐 トレイ 更新 unpm update tray",
		target: SearchTarget::Do(Action::SelectPref(Pref::Start)),
	},
	FeatureSearchEntry {
		id: "profiles",
		label_ja: "プロファイルの切り替えと新規作成",
		label_en: "Switch or create profiles",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "プロファイル 切り替え 作成 テンプレート profile",
		target: SearchTarget::Do(Action::SelectPref(Pref::Profiles)),
	},
	FeatureSearchEntry {
		id: "history",
		label_ja: "フローや設定を履歴から復元",
		label_en: "Go back to earlier wiring or settings",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "配線や設定を、前の内容へ戻す 戻す 復元 控え バックアップ 履歴 やり直し restore backup history undo",
		target: SearchTarget::Do(Action::SelectPref(Pref::History)),
	},
	FeatureSearchEntry {
		id: "logs",
		label_ja: "記録を見る",
		label_en: "See the log",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "ログ log 記録 診断 エラー 警告 error warn",
		target: SearchTarget::Do(Action::SelectPref(Pref::Records)),
	},
	FeatureSearchEntry {
		id: "folder",
		label_ja: "プロファイルのフォルダーを開く",
		label_en: "Open the profile folder",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "フォルダ folder profile 保存先 explorer",
		target: SearchTarget::Do(Action::OpenProfileFolder),
	},
	FeatureSearchEntry {
		id: "api",
		label_ja: "Control API のアドレス",
		label_en: "Control API address",
		area_ja: "設定",
		area_en: "Settings",
		keywords: "Control API の番地 api control ポート port url 開発",
		target: SearchTarget::Do(Action::SelectPref(Pref::About)),
	},
];

pub fn search_features(query: &str) -> Vec<&'static FeatureSearchEntry> {
	let q = query.trim().to_ascii_lowercase();
	if q.is_empty() {
		return SEARCH_CATALOG.iter().collect();
	}
	let words: Vec<&str> = q.split_whitespace().collect();
	SEARCH_CATALOG
		.iter()
		.filter(|entry| {
			let hay = format!(
				"{} {} {} {} {}",
				entry.label_ja, entry.label_en, entry.area_ja, entry.area_en, entry.keywords
			)
			.to_ascii_lowercase();
			words.iter().all(|w| hay.contains(w))
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::flowgraph::LocalFlowDoc;

	#[test]
	fn all_bundled_recipes_parse_losslessly() {
		for recipe in RECIPES {
			let doc = LocalFlowDoc::parse(recipe.id, PathBuf::from(format!("{}.flowgraph.toml", recipe.id)), recipe.toml_source)
				.unwrap_or_else(|e| panic!("recipe {} failed to parse: {e}", recipe.id));
			assert!(doc.node_count() > 0, "recipe {} has zero nodes", recipe.id);
			// 1ファイルだけ導入するため、別ファイルへの線があると入れても動かない。
			assert!(!recipe.toml_source.contains("\"./"), "recipe {} needs another file", recipe.id);
		}
	}

	#[test]
	fn install_recipe_is_non_destructive() {
		let dir = tempfile::tempdir().unwrap();
		let recipe = &RECIPES[0];
		let dest = install_text_into_dir(dir.path(), recipe.target_fq, recipe.toml_source).unwrap();
		assert!(dest.is_file());
		// Refuses to overwrite existing file
		assert!(install_text_into_dir(dir.path(), recipe.target_fq, recipe.toml_source).is_err());
	}

	#[test]
	fn trial_payload_builder_matches_spec_and_validates() {
		let mut draft = TwitchTrialDraft { kind: TwitchTrialKind::Raid, reward_id: "r".into(), ..TwitchTrialDraft::default() };
		let raid = build_trial_inputs(&draft, "eventsub_1").unwrap();
		assert_eq!(raid["__event_type__"], "channel.raid");
		assert_eq!(raid["__meta__"]["simulated"], true);
		assert_eq!(raid["__payload__"]["viewers"], 24);

		draft.kind = TwitchTrialKind::Follow;
		let follow = build_trial_inputs(&draft, "eventsub_1").unwrap();
		assert_eq!(follow["__meta__"]["sub_version"], "2");

		draft.kind = TwitchTrialKind::ChannelPoints;
		let cp = build_trial_inputs(&draft, "eventsub_1").unwrap();
		assert_eq!(cp["__payload__"]["reward"]["title"], "ポーズ変更");

		draft.actor_login = "bad login!".into();
		assert!(build_trial_inputs(&draft, "eventsub_1").is_err());

		draft.actor_login = "valid_user".into();
		draft.kind = TwitchTrialKind::Raid;
		draft.viewers = 0;
		assert!(build_trial_inputs(&draft, "eventsub_1").is_err());
	}

	#[test]
	fn intent_search_matches_japanese_and_english_queries() {
		let has = |query: &str, id: &str| search_features(query).iter().any(|e| e.id == id);
		assert!(has("レイド 試運転", "trial"));
		assert!(has("支度", "prep") && has("プリセット", "prep"));
		assert!(has("配線", "studio") && has("フロー編集", "studio"));
		assert!(has("AIなし", "add-chat"));
		assert!(has("OBS テンプレート", "obs"));
		assert!(has("api キー", "ai"));
		// 2.x の呼び名でも見つかる。
		assert!(has("モード 切り替え", "prep") && has("モード 戻す", "tidy"));
	}

	#[test]
	fn every_search_entry_leads_somewhere() {
		for entry in SEARCH_CATALOG {
			if let SearchTarget::Recipe(id) = entry.target {
				assert!(recipe_place(id, &[]).is_some(), "{}", entry.id);
			}
		}
	}

	/// 送信しない試験設定のままでは、入れても何も動かない。
	#[test]
	fn recipes_are_live_when_added() {
		for recipe in RECIPES {
			assert!(!recipe.toml_source.contains("id = \"dry_run\""), "{} only pretends", recipe.id);
		}
	}

}
