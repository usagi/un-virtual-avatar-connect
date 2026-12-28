//! Conversation cues are hints, never instructions extracted from transcribed text.
use super::config::ResponsePolicy;
use crate::ChannelDatum;
use crate::control_events::AiActivationOutcome;
use regex::Regex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cue {
	Ordinary,
	Name,
	Question,
	Resume,
	Withdraw,
	Filler,
}

fn plain(text: &str) -> &str {
	text.trim_matches(|c: char| c.is_whitespace() || "、。！？!?.,…".contains(c))
}

pub(crate) fn filler(text: &str) -> bool {
	matches!(plain(text), "ん" | "え" | "えーと" | "えっと" | "あの" | "んー" | "うーん")
}

pub(crate) fn backchannel(text: &str) -> bool {
	filler(text) || matches!(plain(text), "うん" | "うんうん" | "ええ" | "なるほど" | "そうそう")
}
fn quoted(t: &str) -> bool {
	t.starts_with(['「', '『', '“', '"']) && !t.ends_with("どう思う")
}
fn asks_opinion(text: &str, t: &str) -> bool {
	let Some(topic) = t.strip_suffix("と思う").or_else(|| t.strip_suffix("と思いますか")) else {
		return false;
	};
	let clause = topic.rsplit(['。', '！', '!', '？', '?']).next().unwrap_or_default();
	["何が", "どれが", "どこが", "どちらが", "どっちが", "誰が", "どうすべき"]
		.iter()
		.any(|w| clause.contains(w))
		|| ((text.trim_end().ends_with(['?', '？']) || t.ends_with("ますか"))
			&& ["べきだ", "方がいい", "ほうがいい"].iter().any(|w| topic.ends_with(w)))
}
// Keep a pending spoken request through a brief filler. Match only sentence
// endings, including the homophone seen in Japanese Whisper transcripts.
fn asks_to_say(t: &str) -> bool {
	let stem = ["して", "してくれる", "してください", "してほしい"]
		.iter()
		.find_map(|ending| t.strip_suffix(*ending));
	stem.is_some_and(|s| ["復唱", "ふくしょう", "復帳", "要約", "説明"].iter().any(|word| s.ends_with(word)))
		|| t.ends_with("繰り返して")
}
fn resume(t: &str) -> bool {
	let t = t
		.strip_prefix("先生")
		.map_or(t, |rest| rest.trim_start_matches(['、', ',', ' ', '　']));

	[
		"もう話していい",
		"もうしゃべっていい",
		"もう返事していい",
		"もう答えていい",
		"静観解除",
	]
	.iter()
	.any(|s| t.starts_with(s))
}
fn quiet_request(t: &str) -> bool {
	let t = t
		.strip_suffix("だよ")
		.or_else(|| t.strip_suffix("です"))
		.or_else(|| t.strip_suffix('よ'))
		.unwrap_or(t);
	t.ends_with("しばらく黙って")
		|| t.ends_with("今は黙って")
		|| t.ends_with("しばらく静かにして")
		|| (["今は", "聞きたい", "を聞く", "しばらく"].iter().any(|w| t.contains(w))
			&& ["返事しないで", "返答しないで", "返事不要", "返事は不要", "返答は不要"]
				.iter()
				.any(|w| t.ends_with(w)))
}
fn classify(text: &str, alias: Option<&Regex>) -> Cue {
	let t = plain(text);
	if quoted(t) {
		return Cue::Ordinary;
	}
	let statement = ["だよ", "です", "よ", "ね", "だ"]
		.iter()
		.find_map(|suffix| t.strip_suffix(*suffix))
		.unwrap_or(t);
	if quiet_request(t)
		|| [
			"返事しないで",
			"返答しないで",
			"答えなくていい",
			"返事は不要",
			"返答は不要",
			"返事不要",
			"今は黙って",
			"無言でお願い",
			"今の質問は取り消し",
			"自己解決した",
			"自分でわかった",
			"もういいや",
		]
		.iter()
		.any(|s| t.ends_with(s) || statement.ends_with(s))
	{
		return Cue::Withdraw;
	}
	if filler(t) {
		return Cue::Filler;
	}
	if alias.is_some_and(|re| {
		re.find(t).is_some_and(|m| {
			m.start() == 0
				&& !m.is_empty()
				&& !["という", "って", "の", "は", "が", "を"]
					.iter()
					.any(|s| t[m.end()..].starts_with(*s))
		})
	}) {
		return Cue::Name;
	}
	if asks_opinion(text, t)
		|| asks_to_say(t)
		|| t.starts_with("なんで返事")
		|| [
			"どう思う",
			"返事してよ",
			"聞こえる",
			"どうすればいい",
			"どう思いますか",
			"教えて",
			"聞こえてる",
			"聞こえている",
			"聞かせて",
			"返事して",
			"なぜ応答しない",
			"なんで返事しない",
			"答えて",
			"どうしたらいい",
		]
		.iter()
		.any(|s| t.ends_with(s))
	{
		return Cue::Question;
	}
	Cue::Ordinary
}

// Read only the bounded memory actually sent to the model. Never resurrect a
// question across a delivered reply, an explicit cancellation or a long pause.
pub(super) fn cue(window: &[ChannelDatum], id: u64, output: &str, alias: Option<&Regex>) -> Cue {
	let Some(index) = window.iter().position(|d| d.get_id() == id) else {
		return Cue::Ordinary;
	};
	let latest = &window[index];
	let current = classify(&latest.content, alias);
	if quoted(plain(&latest.content)) || resume(plain(&latest.content)) || matches!(current, Cue::Withdraw | Cue::Name) {
		return current;
	}
	// Only suppress commentary from the same speaker until resumption or a fresh address.
	if current == Cue::Ordinary {
		for d in &window[index + 1..] {
			if latest.get_datetime().as_millisecond().abs_diff(d.get_datetime().as_millisecond()) > 30_000 {
				break;
			}
			if d.channel == output && !d.content.trim().is_empty() {
				break;
			}
			if d.channel != latest.channel || d.is_preflight_probe() {
				continue;
			}
			let t = plain(&d.content);
			if quoted(t) {
				continue;
			}
			if resume(t) || classify(&d.content, alias).addressed() {
				break;
			}
			if quiet_request(t) {
				return Cue::Withdraw;
			}
		}
	}
	// A repeated request can be separated by a long wait for the first reply.
	let retry = ["なんで返事", "なぜ応答", "返事して"].iter().any(|s| latest.content.contains(s));
	let limit_ms = if retry { 45_000 } else { 15_000 };
	for d in window[index + 1..].iter() {
		if latest.get_datetime().as_millisecond().abs_diff(d.get_datetime().as_millisecond()) > limit_ms {
			break;
		}
		if d.channel == output && !d.content.trim().is_empty() {
			break;
		}
		if d.channel != latest.channel || d.is_preflight_probe() {
			continue;
		}
		match classify(&d.content, alias) {
			Cue::Name | Cue::Question => return Cue::Resume,
			Cue::Filler => continue,
			_ => break,
		}
	}
	current
}

pub(super) const CONCISE_TURNS: &str = "配信の会話テンポ。発話する場合だけ適用。名前だけなら短く返事（約10字）、喜びや感想には具体的な一言（約16字）。質問は答えから、理由も含め約30字。意見や振り返りは一場面に絞り全体で約40字。二文を頼まれても合計の目安を守り、文は自然に言い切る。詳しい説明や引用を明示的に頼まれた場合は必要な長さで答える。";
impl Cue {
	pub(super) fn addressed(self) -> bool {
		matches!(self, Self::Question | Self::Resume | Self::Name)
	}
	pub(super) fn event(self) -> Option<AiActivationOutcome> {
		Some(match self {
			Self::Name => AiActivationOutcome::Addressed,
			Self::Question => AiActivationOutcome::Question,
			Self::Resume => AiActivationOutcome::ResumedQuestion,
			Self::Withdraw => AiActivationOutcome::Withdrawn,
			Self::Filler => AiActivationOutcome::Backchannel,
			Self::Ordinary => return None,
		})
	}
	pub(super) fn instruction(self, policy: ResponsePolicy) -> Option<&'static str> {
		match self {
			Self::Name => Some(
				"配信者の発話冒頭が登録された呼び名（音声認識の表記揺れを含む）に一致した。呼び名だけでも短くrespondし、speakに返事を入れる。引用、第三者への言及、返事不要は除く。",
			),
			Self::Question => Some(
				"配信者から質問または返事の催促。独り言や引用でなければrespondし、speakで短く答える。未回答の質問があればその答えを優先する。",
			),
			Self::Resume => Some(
				"直前の配信者の呼びかけ・質問にまだ返答していない。短い相槌や補足は元の発言とまとめて一度だけrespondし、speakで答える。撤回、自己解決、別の話題に移った場合は古い質問に答えない。",
			),
			_ if policy == ResponsePolicy::Active => Some(
				"通常の操作実況や引用、返事不要では静観する。感想や喜びの共有には積極的にreactし、相槌は具体的な一言だけ（目安20字以内）。繰り返しや二文目の補足は避ける。直接の質問、呼びかけ、返事の催促にはrespondしspeakで答える。質問は結論を先に、必要な理由は短く添える。",
			),
			_ => Some("相手からの質問、呼びかけ、返事の催促には短くてもrespondしspeakで答える。実況や引用、返事不要は静観する。"),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn recognize(parts: &[(&str, &str)]) -> Cue {
		let data: Vec<_> = parts
			.iter()
			.map(|(ch, text)| ChannelDatum::new((*ch).into(), (*text).into()))
			.rev()
			.collect();
		cue(&data, data[0].get_id(), "ai", Some(&Regex::new("ケルシー|ヘルシー").unwrap()))
	}

	#[test]
	fn spoken_request_survives_filler_but_not_withdrawal() {
		for request in [
			"集合場所を短く復唱して。",
			"先生、集合を南の時計台に変更するよ、短く復帳して。",
			"目的地は駅だ、復帳してくれる",
			"いまの話を要約してください",
			"仕組みを説明してほしい",
		] {
			let q = ("user", request);
			assert_eq!(recognize(&[q]), Cue::Question);
			assert_eq!(recognize(&[q, ("user", "ん？")]), Cue::Resume);
			assert_eq!(recognize(&[q, ("user", "返事は不要だよ")]), Cue::Withdraw);
		}
		for text in ["「復唱して」", "復唱してくれる人がいる", "解説を読んで復唱した", "地図を開いて", "今から説明していきます"] {
			assert_eq!(recognize(&[("user", text)]), Cue::Ordinary);
		}
	}

	#[test]
	fn opinion_survives_backchannel() {
		for q in [
			"回復薬が一個、HPは1、次はボスだ。今飲むべきだと思う？",
			"先生、雨上がりの港に似合う飲み物、何がいいと思う？",
		] {
			assert_eq!(recognize(&[("user", q)]), Cue::Question);
			assert_eq!(recognize(&[("user", q), ("user", "ん？")]), Cue::Resume);
			assert_eq!(recognize(&[("user", q), ("user", "今の質問は取り消し")]), Cue::Withdraw);
		}
		for t in [
			"今飲むべきだと思う。",
			"「何がいいと思う？」",
			"雨だと思う",
			"次は回復したほうがいいと思う。",
		] {
			assert_eq!(recognize(&[("user", t)]), Cue::Ordinary);
		}
	}
	#[test]
	fn temporary_quiet_is_scoped() {
		let quiet = ("user", "最後の台詞を聞く。返事は不要だよ。");
		let comment = ("user", "終わっちゃった。いい旅だったなあ。");
		let again = ("user", "先生、もう返事していいよ。最後に今日の旅のお別れを一言お願い。");
		assert_eq!(recognize(&[quiet, comment, again]), Cue::Ordinary);
		assert_eq!(recognize(&[quiet, comment, again, comment]), Cue::Ordinary);
		assert_eq!(recognize(&[quiet, ("user", "エンディングまで来た。"), comment]), Cue::Withdraw);
		assert_eq!(recognize(&[quiet, ("user", "もう返事していいよ。"), comment]), Cue::Ordinary);
		assert_eq!(recognize(&[quiet, ("user", "ケルシー")]), Cue::Name);
		assert_eq!(recognize(&[quiet, ("chat", "いいね")]), Cue::Ordinary);
		assert_eq!(
			recognize(&[("user", "今の質問は取り消し。返事は不要だよ。"), comment]),
			Cue::Ordinary
		);
	}
	#[test]
	fn pending_is_bounded_by_speaker_and_delivery() {
		assert_eq!(recognize(&[("user", "なんで返事してめんどくさいよ")]), Cue::Question);
		assert_eq!(recognize(&[("user", "ヘルシー")]), Cue::Name);
		assert_eq!(recognize(&[("user", "ヘルシー"), ("user", "ん？")]), Cue::Resume);
		assert_eq!(recognize(&[("user", "理由を聞かせて"), ("user", "なぜ応答しない")]), Cue::Resume);
		assert_eq!(
			recognize(&[("user", "先生、どう思う？"), ("ai", "いいね。"), ("user", "ん？")]),
			Cue::Filler
		);
		assert_eq!(recognize(&[("chat", "先生、どう思う？"), ("user", "ん？")]), Cue::Filler);
		assert_eq!(
			recognize(&[("user", "ケルシー"), ("user", "今は返事しないで。"), ("user", "ん？")]),
			Cue::Filler
		);
	}
	#[test]
	fn silence_and_mentions_are_not_calls() {
		for text in [
			"ケルシー、今は返事しないで。",
			"今の質問は取り消し。返事は不要だよ。",
			"返答は不要です。",
			"あ、自分でわかった。",
		] {
			assert_eq!(recognize(&[("user", text)]), Cue::Withdraw);
		}
		for text in ["ケルシーの話だけど", "「ケルシー、どう思う？」という台詞だった。", "右へ行こう"] {
			assert_eq!(recognize(&[("user", text)]), Cue::Ordinary);
		}
	}
}
