//! ブラウザーで開いた、ほかの Web ページからの操作を断る。
//!
//! この PC の中だけで待っていても、ブラウザーは外のページの求めに応じて `127.0.0.1` へ送る。
//! ブラウザーは送り元を必ず名乗る(`Origin`、GET では `Sec-Fetch-Site`)ので、それで見分ける。
//! 名乗らない相手(道具、ほかの U.N. アプリ、スクリプト)は今までどおり通す。

use std::collections::HashSet;
use std::net::IpAddr;

use actix_web::body::{BoxBody, MessageBody};
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::{header, Method};
use actix_web::middleware::Next;
use actix_web::web::Data;
use actix_web::{Error, HttpResponse};

use super::stage::own;

pub struct OriginGuard {
	/// 設定 `web_ui_allowed_origins`。
	allowed: HashSet<String>,
	/// 受けた文字がそのまま入力になる GET の住所。
	input_gets: HashSet<String>,
}

impl OriginGuard {
	pub fn new(allowed: &[String], input_gets: impl IntoIterator<Item = String>) -> Self {
		Self {
			allowed: allowed.iter().map(|o| o.trim().trim_end_matches('/').to_ascii_lowercase()).collect(),
			input_gets: input_gets.into_iter().collect(),
		}
	}

	fn refusal(&self, req: &ServiceRequest) -> Option<&'static str> {
		let text = |name: header::HeaderName| req.headers().get(name).map(|v| v.to_str().unwrap_or("?").to_ascii_lowercase());
		let host = text(header::HOST);
		// 自作のページは、別の名前でだけ開く。そこからは、ページ自身の物しか読めない。
		let own_origin = text(header::ORIGIN).is_some_and(|o| o.split_once("://").is_some_and(|(_, a)| host_only(a) == own::HOST));
		let own_page = req.match_info().as_str().starts_with(own::PREFIX);
		if own_page != is_own_page(req.headers()) || (own_origin && !own_page) {
			return Some("own page");
		}
		// 外の名前をこの PC へ向けたページ(DNS rebinding)。Origin と Host がそろうので、名前で見分ける。
		if req.peer_addr().is_some_and(|p| p.ip().is_loopback()) && host.as_deref().is_some_and(|h| !is_local_name(h)) {
			return Some("host");
		}
		if let Some(origin) = text(header::ORIGIN) {
			let authority = origin.split_once("://").map(|(_, a)| a);
			let ours = authority.is_some_and(|a| Some(a) == host.as_deref() || is_this_pc(a));
			return (!ours && !self.allowed.contains(&origin)).then_some("origin");
		}
		let site = req.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok());
		let input = req.method() == Method::GET && self.input_gets.contains(req.path().trim_end_matches('/'));
		(input && site == Some("cross-site")).then_some("site")
	}
}

/// 自作のページのための名前で開かれているか。
pub(super) fn is_own_page(headers: &header::HeaderMap) -> bool {
	headers.get(header::HOST).and_then(|h| h.to_str().ok()).is_some_and(|h| host_only(h).eq_ignore_ascii_case(own::HOST))
}

fn host_only(authority: &str) -> &str {
	if let Some(v6) = authority.strip_prefix('[') {
		return v6.split(']').next().unwrap_or(v6);
	}
	authority.rsplit_once(':').map_or(authority, |(host, _)| host)
}

/// IP の番地か、家の中だけで通じる名前か。
fn is_local_name(authority: &str) -> bool {
	let host = host_only(authority);
	host.parse::<IpAddr>().is_ok() || !host.contains('.') || host.ends_with(".local") || host.ends_with(".localhost")
}

/// この PC の中のページか。`absolute` は、OBS が「ローカル ファイル」の HTML に付ける名前。
fn is_this_pc(authority: &str) -> bool {
	let host = host_only(authority);
	matches!(host, "localhost" | "absolute") || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub async fn refuse_other_sites(req: ServiceRequest, next: Next<impl MessageBody + 'static>) -> Result<ServiceResponse<BoxBody>, Error> {
	let refusal = req.app_data::<Data<OriginGuard>>().and_then(|guard| guard.refusal(&req));
	if let Some(kind) = refusal {
		let from = req.headers().get(header::ORIGIN).or_else(|| req.headers().get(header::HOST));
		log::warn!(
			"《Web》 ほかの Web ページからの操作を断りました: {} {} from={:?} ({kind})。使いたいページなら、設定の web_ui_allowed_origins に書いてください。",
			req.method(),
			req.path(),
			from
		);
		return Ok(req.into_response(HttpResponse::Forbidden().json(serde_json::json!({
			"error": "other_site_refused",
			"reason": "ほかの Web ページからの操作は受け付けません。使いたいページなら、設定の web_ui_allowed_origins に書いてください。"
		}))));
	}
	next.call(req).await.map(ServiceResponse::map_into_boxed_body)
}

#[cfg(test)]
mod tests {
	use super::*;
	use actix_web::{middleware::from_fn, test, web, App};

	#[actix_web::test]
	async fn only_pages_of_this_pc_may_operate() {
		let guard = Data::new(OriginGuard::new(&["https://overlay.example/".into()], ["/say".into()]));
		let ok = || async { HttpResponse::Ok().finish() };
		let app = test::init_service(
			App::new()
				.app_data(guard)
				.route("/say", web::get().to(ok))
				.route("/output", web::get().to(ok))
				.route("/shutdown", web::post().to(ok))
				.route("/own/{address:.*}", web::get().to(ok))
				.wrap(from_fn(refuse_other_sites)),
		)
		.await;
		let host = ("host", "127.0.0.1:57000");
		let own = ("host", "stage.localhost:57000");
		let cases: [(&str, &str, &[(&str, &str)], u16); 25] = [
			("POST", "/shutdown", &[host], 200),
			("POST", "/shutdown", &[], 200),
			("POST", "/shutdown", &[host, ("origin", "http://127.0.0.1:57000")], 200),
			("POST", "/shutdown", &[host, ("origin", "http://localhost:5173")], 200),
			("POST", "/shutdown", &[host, ("origin", "http://absolute")], 200),
			("POST", "/shutdown", &[host, ("origin", "https://overlay.example")], 200),
			("POST", "/shutdown", &[host, ("origin", "https://evil.example")], 403),
			("POST", "/shutdown", &[host, ("origin", "https://127.0.0.1.evil.example")], 403),
			("POST", "/shutdown", &[host, ("origin", "null")], 403),
			("POST", "/shutdown", &[("host", "evil.example:57000"), ("origin", "http://evil.example:57000")], 403),
			("GET", "/output", &[("host", "evil.example:57000")], 403),
			("GET", "/output", &[("host", "studio-pc.local:57000")], 200),
			("GET", "/output", &[host, ("sec-fetch-site", "cross-site")], 200),
			("GET", "/say", &[host, ("sec-fetch-site", "cross-site")], 403),
			("GET", "/say", &[host, ("sec-fetch-site", "none")], 200),
			("GET", "/say", &[("host", "[::1]:57000")], 200),
			("GET", "/own/live/", &[own], 200),
			("GET", "/own/live/feed", &[own, ("origin", "http://stage.localhost:57000")], 200),
			("GET", "/own/live/", &[host], 403),
			("GET", "/%6fwn/live/", &[host], 403),
			("GET", "/own/live/", &[], 403),
			("GET", "/output", &[own], 403),
			("GET", "/output", &[("host", "STAGE.localhost:57000")], 403),
			("POST", "/shutdown", &[own, ("origin", "http://stage.localhost:57000")], 403),
			("POST", "/shutdown", &[host, ("origin", "http://stage.localhost:57000")], 403),
		];
		for (method, uri, headers, want) in cases {
			let mut req = test::TestRequest::with_uri(uri)
				.method(method.parse().unwrap())
				.peer_addr("127.0.0.1:50000".parse().unwrap());
			for header in headers {
				req = req.insert_header(*header);
			}
			assert_eq!(test::call_service(&app, req.to_request()).await.status(), want, "{method} {uri} {headers:?}");
		}
	}
}
