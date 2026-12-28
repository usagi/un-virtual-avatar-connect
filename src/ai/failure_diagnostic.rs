//! Persist categories only: provider messages can contain prompts, URLs or secrets.
use super::openai_responses::ResponsesClientError;

pub(super) fn classify(error: &anyhow::Error) -> (&'static str, Option<u16>) {
	for cause in error.chain() {
		if let Some(error) = cause.downcast_ref::<ResponsesClientError>() {
			return match error {
				ResponsesClientError::Api { status, body } => (api_category(*status, body), Some(*status)),
				ResponsesClientError::Stream { code, kind, .. } => (stream_category(code.as_deref(), kind.as_deref()), None),
				ResponsesClientError::Login(super::chatgpt::LoginError::Network) => ("transport", None),
				ResponsesClientError::Login(_) => ("login", None),
				ResponsesClientError::Transport(_) => ("transport", None),
				ResponsesClientError::Decode { .. } => ("response_decode", None),
				ResponsesClientError::Encode(_) => ("request_encode", None),
				ResponsesClientError::Build(_) => ("client_build", None),
			};
		}
	}
	("other", None)
}

/// 流し始めた後のエラーには HTTP の状態が無い。種類は code だけで決める。
fn stream_category(code: Option<&str>, kind: Option<&str>) -> &'static str {
	match code {
		_ if out_of_funds(code) || kind == Some("insufficient_quota") => "quota_exhausted",
		_ if plan_category(code).is_some() => plan_category(code).unwrap_or("api"),
		Some("rate_limit_exceeded") => "rate_limited",
		Some("invalid_api_key") => "authentication",
		Some("server_error") => "provider_unavailable",
		_ => "api",
	}
}

/// 残高か、決めておいた上限を使い切った。待っても直らない。
fn out_of_funds(code: Option<&str>) -> bool {
	matches!(
		code,
		Some(
			"credit_balance_exhausted"
				| "insufficient_quota"
				| "organization_spend_limit_exceeded"
				| "project_spend_limit_exceeded"
				| "api_key_spend_limit_exceeded"
				| "organization_usage_limit_exceeded"
		)
	)
}

/// ChatGPT のプランで使う時だけ返るコード。
fn plan_category(code: Option<&str>) -> Option<&'static str> {
	Some(match code? {
		"subscription_sharing_usage_limit_exceeded" => "plan_limit",
		"subscription_sharing_user_not_eligible" => "plan_unavailable",
		"subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" => "provider_unavailable",
		// 許可を後から取り消した時も、ログインし直せば選び直せる。
		"subscription_sharing_invalid_user" | "chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context" => "login",
		_ => return None,
	})
}

/// 記録に残してよいコード。文章や URL、鍵が混ざらないよう、短い記号だけを通す。
pub(super) fn plain_code(code: &str) -> Option<String> {
	let plain = (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
	plain.then(|| code.to_string())
}

/// 提供元が返したエラーのコード。
pub(super) fn provider_code(error: &anyhow::Error) -> Option<String> {
	let code = error.chain().find_map(|cause| match cause.downcast_ref::<ResponsesClientError>()? {
		ResponsesClientError::Stream { code, kind, .. } => code.clone().or_else(|| kind.clone()),
		ResponsesClientError::Api { body, .. } => body_code(body),
		_ => None,
	})?;
	plain_code(&code)
}

fn body_code(body: &str) -> Option<String> {
	let value = serde_json::from_str::<serde_json::Value>(body).ok()?;
	value.pointer("/error/code")?.as_str().map(str::to_string)
}

// Only structured provider error codes are recognized; never copy provider text.
fn api_category(status: u16, body: &str) -> &'static str {
	let code = body_code(body);
	if let Some(category) = plan_category(code.as_deref()) {
		return category;
	}
	if status == 429 {
		if out_of_funds(code.as_deref()) {
			return "quota_exhausted";
		}
		return "rate_limited";
	}
	match status {
		401 => "authentication",
		402 => "quota_exhausted",
		403 => "permission",
		500..=599 => "provider_unavailable",
		_ => "api",
	}
}

pub(super) fn issue(persona: &str, stage: &str, error: &anyhow::Error) -> crate::runtime_health::RuntimeIssue {
	let (category, _) = classify(error);
	let (message, resolution) = match category {
		"quota_exhausted" => (
			"AIのAPI利用残高または利用枠が不足している。",
			"API提供元の残高・利用上限を確認する。解消後、改めて話しかけて応答を確認する。",
		),
		"plan_limit" => (
			"ChatGPTのプランで使える量の上限に達した。",
			"ChatGPTの設定の「使用量」で、プランとこのアプリの上限を確認する。",
		),
		"plan_unavailable" => (
			"このChatGPTのアカウントでは、プランをアプリで使えない。",
			"ChatGPTの契約とワークスペースの設定を確認するか、別のAIサービスを選ぶ。",
		),
		"login" => (
			"ChatGPTのログインが必要。",
			"つなぐ相手のAIで、もう一度ChatGPTにログインする。",
		),
		"authentication" => (
			"AIのAPI認証に失敗した。",
			"AI接続に設定したAPIキーを確認する。変更した設定を保存・適用してから応答を確認する。",
		),
		"permission" => ("AIのAPI利用権限が拒否された。", "APIキーとモデルの利用権限を確認する。"),
		"rate_limited" => (
			"AIのAPI要求が一時的に制限された。",
			"少し待ってから応答を確認する。繰り返す場合はAPIの利用制限を確認する。",
		),
		"provider_unavailable" => ("AI提供元で要求を処理できなかった。", "少し待ってから応答を確認する。"),
		"transport" => ("AI提供元との通信に失敗した。", "ネットワークとAIの接続先を確認する。"),
		_ if stage == "turn_output_parse" => (
			"AIの応答を会話制御として読み取れなかった。",
			"再度の応答でも続く場合は、使用モデルと診断記録を添えて報告する。",
		),
		_ => (
			"AIの応答処理に失敗した。",
			"診断記録の失敗分類とHTTP状態を確認する。繰り返す場合は使用モデルとともに報告する。",
		),
	};
	crate::runtime_health::RuntimeIssue::error(
		format!("ai_reaction:{persona}:{stage}"),
		"ai_reaction",
		category,
		format!("{persona}: {message}"),
		"このAI共演者の直近の応答処理が失敗した。",
		"observability",
		None,
	)
	.with_resolution(resolution)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn failure_diagnostic_preserves_status_through_context_without_body() {
		assert_eq!(api_category(402, ""), "quota_exhausted");
		let error = anyhow::Error::new(ResponsesClientError::Api {
			status: 401,
			body: "secret token and private prompt".into(),
		})
		.context("request failed with private URL");
		assert_eq!(classify(&error), ("authentication", Some(401)));
	}

	#[test]
	fn failure_diagnostic_does_not_guess_from_untrusted_text() {
		assert_eq!(classify(&anyhow::anyhow!("401 model_not_found secret")), ("other", None));
		assert_eq!(
			classify(&anyhow::Error::new(ResponsesClientError::Decode {
				error: "private".into(),
				body: "private".into(),
			})),
			("response_decode", None)
		);
	}

	#[test]
	fn failure_diagnostic_distinguishes_quota_from_transient_limits() {
		for code in ["credit_balance_exhausted", "insufficient_quota"] {
			let body = serde_json::json!({"error":{"code":code,"message":"private secret"}}).to_string();
			assert_eq!(api_category(429, &body), "quota_exhausted");
			assert_eq!(api_category(403, &body), "permission");
		}
		for body in [
			"credit_balance_exhausted",
			r#"{"error":{"message":"insufficient_quota"}}"#,
			r#"{"code":"insufficient_quota"}"#,
			"{}",
		] {
			assert_eq!(api_category(429, body), "rate_limited");
		}
	}

	#[test]
	fn failure_diagnostic_reads_codes_sent_inside_the_stream() {
		for (code, want) in [
			(Some("insufficient_quota"), "quota_exhausted"),
			(Some("project_spend_limit_exceeded"), "quota_exhausted"),
			(Some("subscription_sharing_usage_limit_exceeded"), "plan_limit"),
			(Some("rate_limit_exceeded"), "rate_limited"),
			(Some("server_error"), "provider_unavailable"),
			(None, "api"),
		] {
			let error = ResponsesClientError::Stream { code: code.map(Into::into), kind: None, message: "private".into() };
			assert_eq!(classify(&anyhow::Error::new(error).context("SSE")), (want, None));
		}
	}

	#[test]
	fn failure_diagnostic_keeps_only_a_plain_provider_code() {
		let stream = |code: Option<&str>, kind: &str| {
			anyhow::Error::new(ResponsesClientError::Stream { code: code.map(Into::into), kind: Some(kind.into()), message: "private".into() })
		};
		let unknown = stream(None, "insufficient_quota");
		assert_eq!((classify(&unknown).0, provider_code(&unknown).as_deref()), ("quota_exhausted", Some("insufficient_quota")));
		assert_eq!(provider_code(&stream(Some("new_code"), "x")).as_deref(), Some("new_code"));
		for code in ["see https://example.com", "sk-SECRET", ""] {
			assert_eq!(provider_code(&stream(Some(code), "x")), None);
		}
		let plan = r#"{"error":{"code":"subscription_sharing_usage_limit_exceeded"}}"#;
		assert_eq!(api_category(429, plan), "plan_limit");
		assert_eq!(api_category(403, r#"{"error":{"code":"chatpass_v2_scope_not_authorized"}}"#), "login");
	}

	#[test]
	fn failure_diagnostic_user_guidance_never_contains_provider_body() {
		let error = anyhow::Error::new(ResponsesClientError::Api {
			status: 429,
			body: r#"{"error":{"code":"credit_balance_exhausted","message":"PRIVATE_TOKEN"}}"#.into(),
		});
		let issue = issue("partner-a", "request_or_tool_loop", &error);
		assert_eq!(issue.code, "quota_exhausted");
		assert!(issue.message.contains("残高"));
		assert!(issue.resolution.is_some());
		assert!(!serde_json::to_string(&issue).unwrap().contains("PRIVATE_TOKEN"));
	}
}
