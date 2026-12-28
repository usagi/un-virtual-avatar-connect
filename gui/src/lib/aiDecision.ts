import type { AiActivationOutcome, ControlEvent } from "./types";

const reason: Record<AiActivationOutcome, string> = {
	accepted: "入力を受信",
	activated: "応答を判断中",
	skipped_by_score: "起動条件に届かず見送り",
	skipped_by_min_interval: "応答間隔の制限で見送り",
	discarded_superseded: "後続の発言で古い処理を取り下げ",
	discarded_undelivered: "音声を届けられず取り下げ",
	addressed: "呼びかけ候補を検出",
	question: "質問・返事の催促を検出",
	resumed_question: "未回答の問いを引き継いで判断",
	withdrawn: "返答不要・取り消しのため見送り",
	backchannel: "短い相槌への重複返答を抑制",
	waiting_for_reply: "発話開始前に後続の入力を検出",
};

export function describeAiDecision(ev: Extract<ControlEvent, {kind:"ai_activation_decision"|"ai_turn_decision"}>) {
	const id = ev.persona_id + " · " + ev.observation_channel + " #" + ev.observation_datum_id + "  ";
	if (ev.kind === "ai_turn_decision") {
		const action = {observe:"静観", close:"会話終了", respond:"返答", react:"リアクション"}[ev.action];
		return id + action + (ev.speak ? "　" + ev.speak.slice(0, 120) : "（発話なし）");
	}
	return id + (reason[ev.outcome] ?? ev.outcome)
		+ (ev.speech_floor_wait_ms ? " · 発話権待ち " + ev.speech_floor_wait_ms + " ms" : "")
		+ (ev.score == null ? "" : " · 判定 " + ev.score + " / " + ev.threshold)
		+ (ev.remaining_interval_secs == null ? "" : " · 残り " + ev.remaining_interval_secs + " 秒");
}
