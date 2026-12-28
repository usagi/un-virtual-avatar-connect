use crate::conf::Conf;
use crate::state::SharedState;
use crate::{ai, managed_app, shutdown, Result};
use std::sync::Arc;

pub(super) async fn spawn_ai_services(conf: &Conf, state: &SharedState) -> Result<Vec<tokio::task::JoinHandle<()>>> {
	let ai_tx = state.read().await.ai_observation_tx.clone();
	Ok(ai::spawn_all(&conf.ai, state.clone(), ai_tx).await?)
}

pub(super) async fn spawn_managed_app_monitor(state: &SharedState, shutdown: Arc<shutdown::ShutdownBroker>) {
	let s = state.read().await;
	let registry = s.managed_apps.clone();
	let event_tx = s.control_event_tx.clone();
	tokio::spawn(async move {
		managed_app::run_monitor(registry, event_tx, shutdown).await;
	});
}
