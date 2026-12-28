pub mod control;
pub mod gui;
#[cfg(feature = "embed-gui")]
mod gui_embedded;
mod gui_path;
pub mod input;
pub mod obs_template;
pub mod origin_guard;
pub mod output;
pub mod stage;
pub use output::OutputPaths;
pub mod status;
pub mod web_input;
mod ws;

use actix_web::{get, HttpResponse};
pub use ws::{websocket, WebSocketServer, WsServerPayload, WsServerPayloadChannelData, WsServerPayloadChannelDatum};

static FAVICON_ICO: &[u8] = include_bytes!("../../favicon.ico");

#[get("/favicon.ico")]
pub async fn favicon() -> HttpResponse {
	HttpResponse::Ok().content_type("image/x-icon").body(FAVICON_ICO)
}
