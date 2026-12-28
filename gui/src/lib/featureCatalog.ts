import type { TabId } from "./tabs.svelte";

export type FeatureEntry = { id: string; tab: TabId; label: string; keywords: string };
// Concrete entry points to existing controls, not a claim to index every graph node.
export const FEATURES: FeatureEntry[] = [
	{ id: "flowgraph-state", tab: "flowgraph", label: "処理状態の保存・復元", keywords: "カウンター 状態保持 再読込 snapshot live" },
	{ id: "flowgraph-recovery", tab: "flowgraph", label: "Flowgraphを履歴から復元", keywords: "削除 バックアップ 過去 戻す" },
	{ id: "connection-setup", tab: "resources", label: "用途から接続を準備", keywords: "目的別ガイド 初期設定 導入 Twitch OBS 認証 資格情報 AIなし VOICEVOX" },
	{ id: "feature-installed", tab: "flowgraph", label: "導入済み機能の管理", keywords: "削除 依存 バックアップ 編集 書出 アンインストール" },
	{ id: "feature-inventory", tab: "flowgraph", label: "保存された全構成", keywords: "全機能 一覧 自作 取込 ファイル 複数 共有 保存先" },
	{ id: "feature-library", tab: "flowgraph", label: "用途から機能を追加", keywords: "通知 イベント通知 クリップ 読み上げ カウンター AIなし 導入 テンプレート" },
	{
		id: "flowgraph-studio",
		tab: "flowgraph",
		label: "Flowgraphの編集・共有",
		keywords: "Flowgraph Studio ファイル一覧 口パク リップシンク 口形 viseme:auto TTS: Speak 読み上げ ノード プログラム 自動化 テンプレート 取込 書出 composition 型",
	},
	{ id: "mode-app-settings", tab: "modes", label: "モード別のアプリ設定", keywords: "連携 起動 終了 最小化 一括保存" },
	{ id: "mode-control", tab: "modes", label: "動作モード・切替計画", keywords: "配信 日常 streaming daily" },
	{ id: "live-ai", tab: "live", label: "AIの個別停止・再開", keywords: "共演者 ミュート" },
	{ id: "voice", tab: "live", label: "マイク入力", keywords: "音声認識 ミュート" },
	{ id: "effects", tab: "live", label: "クイック演出", keywords: "効果" },
	{ id: "game-prep", tab: "live", label: "配信するゲーム", keywords: "配信準備 OBS キャプチャー Twitch タイトル シリーズ 雑談 game" },
	{ id: "preflight", tab: "live", label: "配信前の動作確認", keywords: "自己診断 試運転 テスト Twitchイベントを試す レイド Raid フォロー チャネポ イベント 試す 模擬入力" },
	{ id: "ingress", tab: "live", label: "入力を送る", keywords: "テキスト イベント" },
	{ id: "obs", tab: "live", label: "OBS操作", keywords: "配信 シーン 録画" },
	{ id: "preview", tab: "live", label: "出力プレビュー", keywords: "字幕 画面" },
	{ id: "pause", tab: "live", label: "一括停止・再開", keywords: "音声 AI 出力" },
	{ id: "outputs", tab: "live", label: "出力管理", keywords: "ブラウザー BOS" },
	{ id: "ai-setup", tab: "ai", label: "AIの導入・基本設定", keywords: "モデル 人格 API" },
	{ id: "ai-detail", tab: "ai", label: "AI詳細設定", keywords: "人格 モデル パートナー" },
	{ id: "ai-status", tab: "ai", label: "AI稼働状態", keywords: "停止 再開" },
	{ id: "dictionary-live", tab: "dictionary", label: "読みをすぐ追加", keywords: "辞書 読み上げ 発音" },
	{ id: "dictionary-edit", tab: "dictionary", label: "保存辞書を編集", keywords: "読み上げ 発音" },
	{ id: "twitch", tab: "resources", label: "Twitch接続", keywords: "OAuth 認証 チャット" },
	{ id: "rewards", tab: "resources", label: "チャネポ報酬管理", keywords: "Twitch チャンネルポイント" },
	{ id: "run-with", tab: "resources", label: "連携アプリの起動設定", keywords: "UNAvatar UNMotion run_with 複数 プロファイル" },
	{ id: "sheets", tab: "resources", label: "Google Sheets接続", keywords: "OAuth スプレッドシート" },
	{ id: "connections", tab: "resources", label: "アプリ接続診断", keywords: "UNAA/Z process インスタンス" },
	{ id: "vmc", tab: "resources", label: "VMC接続状態", keywords: "モーション" },
	{ id: "snapshot", tab: "observability", label: "現在状態の詳細", keywords: "snapshot 診断" },
	{ id: "events", tab: "observability", label: "リアルタイムイベント", keywords: "ログ 診断" },
	{ id: "commands", tab: "observability", label: "アプリ操作履歴", keywords: "UN App API 診断" },
	{ id: "history", tab: "observability", label: "イベント履歴", keywords: "ログ 診断" },
	{ id: "profiles", tab: "settings", label: "保存プロファイル管理", keywords: "追加 作成 削除 複製 改名 取込 書出 設定 バックアップ 復元" },
	{ id: "appearance", tab: "settings", label: "外観・テーマ", keywords: "色 デザイン" },
	{ id: "reload", tab: "settings", label: "設定の再読込", keywords: "reload 適用" },
	{ id: "connection-info", tab: "settings", label: "このVACの接続情報", keywords: "ping 接続先" },
];

export function matchingFeatures(query: string): FeatureEntry[] {
	const words = query.normalize("NFKC").trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
	return FEATURES.filter(({ label, keywords }) => {
		const text = (label + " " + keywords).normalize("NFKC").toLocaleLowerCase();
		return words.every(word => text.includes(word));
	});
}
