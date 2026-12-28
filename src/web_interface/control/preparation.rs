//! 配信の支度を保存し、いまとの違いを調べ、そろえる。配信そのものは始めない。

use std::time::Duration;

use actix_web::{get, post, put, web, HttpResponse};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::conf::Conf;
use crate::managed_app::{close_politely, ShutdownCfg};
use crate::preparation::{is_program, path_beside, App, Book, ObsLink, Preparation, Trace};
use crate::state::{apply_runtime_mode_transition_full, try_begin_runtime_mode_transition};
use crate::twitch::channel::{same_tags, Change, Channel, Reward, RewardChange};
use crate::SharedState;

/// 起動したばかりの OBS が応えるまで待つ長さ。
const OBS_WAIT: Duration = Duration::from_secs(20);

fn answer(result: Result<Value, String>) -> HttpResponse {
	match result {
		Ok(value) => HttpResponse::Ok().json(value),
		Err(reason) => HttpResponse::UnprocessableEntity().json(json!({"error": "preparation_failed", "reason": reason})),
	}
}

/// 支度で変わること1つ。
#[derive(Debug, Default, Serialize)]
struct Step {
	kind: &'static str,
	/// 名前や値。配線は fq。
	items: Vec<String>,
	/// いまと違う（実行した後なら、変えた）。
	change: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	problem: Option<String>,
}

impl Step {
	fn new(kind: &'static str, item: &str, change: bool) -> Self {
		Self { kind, items: vec![item.to_string()], change, problem: None }
	}

	fn failed(kind: &'static str, item: &str, reason: String) -> Self {
		Self { problem: Some(reason), ..Self::new(kind, item, true) }
	}

	fn end(mut self, result: Result<(), String>) -> Self {
		self.problem = result.err();
		self
	}
}

/// 支度のファイルを書き換える間と、そろえる間は、1つずつ。
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn conf_path(state: &SharedState) -> Result<std::path::PathBuf, String> {
	state.read().await.conf_source_path.clone().ok_or_else(|| "プロファイルを開いていません。".into())
}

async fn load(state: &SharedState) -> Result<(Book, String), String> {
	let path = conf_path(state).await?;
	let (mut book, revision) = Book::load(&path_beside(&path))?;
	let conf = Conf::new_noop_probe(&path).map_err(|e| format!("設定を読めません: {e}"))?;
	book.trace.forget_before(i64::try_from(sysinfo::System::boot_time()).unwrap_or_default().saturating_mul(1000));
	book.trace.mode.take_if(|mode| !conf.modes.contains_key(mode));
	let modes = conf.modes.iter().map(|(id, mode)| (id.as_str(), mode.display_name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(id)));
	Ok((book.with_modes(modes), revision))
}

fn now_ms() -> i64 {
	jiff::Timestamp::now().as_millisecond()
}

fn seen(book: &Book, revision: &str) -> Value {
	json!({"items": book.items, "current": book.current, "paused": book.paused, "last": book.last, "since": book.since, "tidy": book.can_tidy(), "revision": revision})
}

/// 書き込み、休む配線の変化をその場で効かせる。
async fn keep(state: &SharedState, book: &Book) -> Result<String, String> {
	let path = conf_path(state).await?;
	let revision = book.store(&path_beside(&path))?;
	let conf = Conf::new_noop_probe(&path).map_err(|e| format!("設定を読めません: {e}"))?;
	let s = state.read().await;
	let mode = s.runtime_mode_id.read().ok().and_then(|g| g.clone());
	if let Some(rt) = s.flowgraph.read().await.as_ref() {
		rt.recompute_trigger_gate(&conf, mode.as_deref());
	}
	Ok(revision)
}

#[get("/preparations")]
async fn get_book(state: web::Data<SharedState>) -> HttpResponse {
	answer(load(&state).await.map(|(book, revision)| seen(&book, &revision)))
}

#[derive(Deserialize)]
struct Save {
	revision: String,
	items: Vec<Preparation>,
}

#[put("/preparations")]
async fn put_book(state: web::Data<SharedState>, body: web::Json<Save>) -> HttpResponse {
	let Save { revision, items } = body.into_inner();
	answer(
		async {
			let _turn = TURN.lock().await;
			let (mut book, now) = load(&state).await?;
			if now != revision {
				return Err("ほかの画面で変えられていました。読み直したので、もう一度お試しください。".into());
			}
			book.replace(items, now_ms())?;
			let revision = keep(&state, &book).await?;
			Ok(seen(&book, &revision))
		}
		.await,
	)
}

#[derive(Deserialize)]
struct Pick {
	/// `None` なら片付ける。
	id: Option<String>,
}

/// いまと何が変わるか。何も変えない。
#[post("/preparations/check")]
async fn post_check(state: web::Data<SharedState>, body: web::Json<Pick>) -> HttpResponse {
	answer(
		async {
			let (mut book, _) = load(&state).await?;
			let steps = match &body.id {
				Some(id) => {
					let prep = book.find(id).cloned().ok_or("その支度は、もうありません。")?;
					steps(&state, &mut book, &prep, false).await
				}
				None => tidy(&state, &mut book, false).await,
			};
			Ok(json!({"steps": steps}))
		}
		.await,
	)
}

/// そろえる。1つ失敗しても残りは進め、何ができなかったかを返す。
#[post("/preparations/use")]
async fn post_use(state: web::Data<SharedState>, body: web::Json<Pick>) -> HttpResponse {
	answer(
		async {
			let _turn = TURN.try_lock().map_err(|_| "いま、別の支度をそろえています。")?;
			let (mut book, _) = load(&state).await?;
			let done = match &body.id {
				Some(id) => {
					let prep = book.find(id).cloned().ok_or("その支度は、もうありません。")?;
					let done = steps(&state, &mut book, &prep, true).await;
					(book.current, book.last) = (Some(prep.id.clone()), Some(prep.id));
					(book.paused, book.since) = (prep.flows_off, now_ms());
					done
				}
				None if state.read().await.recap.busy() => return Err("配信か録画の途中です。終わってから片付けてください。".into()),
				None => {
					let done = tidy(&state, &mut book, true).await;
					book.release();
					done
				}
			};
			let revision = keep(&state, &book).await?;
			let mut value = seen(&book, &revision);
			value["steps"] = json!(done);
			Ok(value)
		}
		.await,
	)
}

#[get("/preparations/scenes")]
async fn get_scenes() -> HttpResponse {
	answer(async { ObsLink::find()?.scenes().await.map(|(scenes, current)| json!({"scenes": scenes, "current": current})) }.await)
}

#[derive(Deserialize)]
struct Search {
	query: String,
}

#[get("/preparations/categories")]
async fn get_categories(state: web::Data<SharedState>, search: web::Query<Search>) -> HttpResponse {
	answer(async { Ok(json!({"categories": Channel::connect(&state).await?.search(search.query.trim()).await?})) }.await)
}

/// いまの題名・カテゴリー・タグ・場面。新しい支度の下書きに写す。
#[get("/preparations/now")]
async fn get_now(state: web::Data<SharedState>) -> HttpResponse {
	let (info, scene) = tokio::join!(async { Channel::connect(&state).await?.info().await }, async { ObsLink::find()?.scenes().await });
	answer(match (info, scene) {
		(Err(reason), Err(_)) => Err(reason),
		(info, scene) => {
			let info = info.unwrap_or_default();
			let category = (!info.category.id.is_empty()).then_some(info.category);
			Ok(json!({"title": info.title, "category": category, "tags": info.tags, "scene": scene.map(|s| s.1).unwrap_or_default()}))
		}
	})
}

/// いま窓を開いているアプリ。ここから選んで支度に足す。
#[get("/preparations/apps")]
async fn get_apps() -> HttpResponse {
	answer(web::block(open_apps).await.map_err(|e| e.to_string()).flatten().map(|apps| json!({"apps": apps})))
}

#[cfg(windows)]
fn open_apps() -> Result<Vec<App>, String> {
	let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
	let mut apps: Vec<App> = Vec::new();
	for window in crate::flowgraph::nodes::window::game_windows().map_err(|_| "動いているアプリを調べられませんでした。")? {
		let path = window["path"].as_str().unwrap_or_default();
		// Windows 自身の部品は、支度で起動するものではない。
		if !is_program(path) || path.to_lowercase().starts_with(&windir) || apps.iter().any(|a| a.path.eq_ignore_ascii_case(path)) {
			continue;
		}
		let name = match std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy() {
			name if name.eq_ignore_ascii_case("obs64") => "OBS Studio".into(),
			name => name,
		};
		apps.push(App { name: name.into(), path: path.into(), id: String::new() });
	}
	apps.sort_by_key(|a| a.name.to_lowercase());
	Ok(apps)
}

#[cfg(not(windows))]
fn open_apps() -> Result<Vec<App>, String> {
	Err("Windows で利用できます。".into())
}

/// 支度の中身を順に調べ、`act` なら違うところをそろえる。モードの決まりを、支度の中身が上書きする。
async fn steps(state: &SharedState, book: &mut Book, prep: &Preparation, act: bool) -> Vec<Step> {
	let mut all = Vec::new();
	if !prep.mode.is_empty() {
		all.extend(switch_mode(state, &mut book.trace, &prep.mode, act).await);
	}
	for step in close_apps(state, &mut book.trace, &prep.apps_close, act).await {
		add(&mut all, step.unwrap_or_else(|name| Step::failed("close", &name, UNKNOWN.into())));
	}
	for app in &prep.apps {
		let step = start(state, app, act).await;
		if act && step.change && step.problem.is_none() {
			book.trace.open(app.clone(), now_ms());
		}
		add(&mut all, step);
	}
	let started = all.iter().any(|step| step.kind == "app" && step.change && step.problem.is_none());
	let moved = |from: &[String], to: &[String]| from.iter().filter(|fq| !to.contains(fq)).cloned().collect::<Vec<_>>();
	for (kind, items) in [("flow_off", moved(&prep.flows_off, &book.paused)), ("flow_on", moved(&book.paused, &prep.flows_off))] {
		if !items.is_empty() {
			all.push(Step { kind, items, change: true, problem: None });
		}
	}
	let (twitch, obs) = tokio::join!(on_twitch(state, &mut book.trace, prep, act), on_obs(prep, act, started));
	all.extend(twitch);
	all.extend(obs);
	all
}

/// 支度が変えたものを、元へ戻す。できなかった分は控えに残り、もう一度頼める。
async fn tidy(state: &SharedState, book: &mut Book, act: bool) -> Vec<Step> {
	let mut all = Vec::new();
	if let Some(mode) = book.trace.mode.clone() {
		all.extend(switch_mode(state, &mut book.trace, &mode, act).await);
	}
	let opened = book.trace.opened.clone();
	for step in close_apps(state, &mut book.trace, &opened, act).await.into_iter().flatten() {
		add(&mut all, step);
	}
	if !book.paused.is_empty() {
		all.push(Step { kind: "flow_on", items: book.paused.clone(), change: true, problem: None });
	}
	if !book.trace.rewards.is_empty() {
		let back = book.trace.rewards.clone();
		match async { let channel = Channel::connect(state).await?; let known = channel.rewards().await?; Ok::<_, String>((channel, known)) }.await {
			Ok((channel, known)) => {
				all.extend(show_rewards(&channel, &known, |r| back.get(&r.summary.id).copied(), &mut book.trace, act).await);
				if act {
					// 戻せなかったものだけを残す。もう無い報酬は忘れる。
					let failed = all.iter().any(|step| step.kind.starts_with("reward") && step.problem.is_some());
					book.trace.rewards.retain(|id, _| failed && known.iter().any(|r| r.summary.id == *id));
				}
			}
			Err(reason) => all.push(Step::failed("twitch", "Twitch", reason)),
		}
	}
	all
}

/// 同じアプリを、二度書かない。
fn add(all: &mut Vec<Step>, step: Step) {
	match all.iter_mut().find(|old| old.kind == step.kind && old.items == step.items) {
		Some(old) if step.problem.is_some() => *old = step,
		Some(_) => {}
		None => all.push(step),
	}
}

const UNKNOWN: &str = "このアプリは、いまの設定に登録されていません。";
const UNWATCHED: &str = "動いているかを調べられないアプリなので、ここからは閉じられません。";

async fn start(state: &SharedState, app: &App, act: bool) -> Step {
	if !app.id.is_empty() {
		let Ok((entry, status)) = super::managed_app::lookup_entry(state, &app.id).await else {
			return Step::failed("app", &app.name, UNKNOWN.into());
		};
		let step = Step::new("app", &app.name, !status.running);
		if !act || status.running {
			return step;
		}
		return step.end(web::block(move || crate::managed_app::start_entry(&entry)).await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())));
	}
	let path = app.path.clone();
	let result = web::block(move || {
		if !running(&path).is_empty() {
			return Ok(false);
		}
		if act { launch(&path).map(|()| true) } else if std::path::Path::new(&path).is_file() { Ok(true) } else { Err(GONE.to_string()) }
	})
	.await
	.unwrap_or_else(|e| Err(e.to_string()));
	match result {
		Ok(change) => Step::new("app", &app.name, change),
		Err(reason) => Step::failed("app", &app.name, reason),
	}
}

/// 保存の確認に答える時間が重ならないよう、いっぺんに頼む。設定から消えたアプリは、名前だけを返す。
async fn close_apps(state: &SharedState, trace: &mut Trace, apps: &[App], act: bool) -> Vec<Result<Step, String>> {
	let steps = futures_util::future::join_all(apps.iter().map(|app| close(state, app, act))).await;
	if act {
		let failed: Vec<&App> = apps.iter().zip(&steps).filter(|(_, step)| step.as_ref().is_ok_and(|s| s.problem.is_some())).map(|(app, _)| app).collect();
		trace.opened.retain(|app| !apps.contains(app) || failed.contains(&app));
	}
	steps
}

async fn close(state: &SharedState, app: &App, act: bool) -> Result<Step, String> {
	let (pids, how) = if app.id.is_empty() {
		let path = app.path.clone();
		(web::block(move || running(&path)).await.unwrap_or_default(), ShutdownCfg::default())
	} else {
		let (spec, status) = super::managed_app::lookup_spec_status(state, &app.id).await.map_err(|_| app.name.clone())?;
		if !spec.supports_status {
			return Ok(Step::failed("close", &app.name, UNWATCHED.into()));
		}
		(status.pids, spec.shutdown)
	};
	let step = Step::new("close", &app.name, !pids.is_empty());
	Ok(if act && step.change { step.end(close_politely(&pids, how).await) } else { step })
}

const GONE: &str = "アプリが見つかりません。場所が変わったかもしれません。";

/// その場所のアプリの、動いている番号。
fn running(path: &str) -> Vec<u32> {
	use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
	let mut system = sysinfo::System::new();
	system.refresh_processes_specifics(ProcessesToUpdate::All, false, ProcessRefreshKind::nothing().with_exe(UpdateKind::Always));
	let name = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy();
	// 管理者として動くアプリは場所を読めないので、名前で見分ける。
	let ours = |p: &&sysinfo::Process| match p.exe() {
		Some(exe) => exe.to_string_lossy().eq_ignore_ascii_case(path),
		None => p.name().to_string_lossy().eq_ignore_ascii_case(&name),
	};
	system.processes().values().filter(ours).map(|p| p.pid().as_u32()).collect()
}

fn launch(path: &str) -> Result<(), String> {
	let program = std::path::Path::new(path);
	if !is_program(path) || !program.is_file() {
		return Err(GONE.into());
	}
	let mut command = std::process::Command::new(program);
	// OBS のように、自分のフォルダーから始めないと動かないアプリがある。
	command.current_dir(program.parent().unwrap_or(program));
	command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		// 窓を持たないアプリの黒い画面を出さない。
		command.creation_flags(0x0800_0000);
	}
	match command.spawn() {
		Ok(_) => Ok(()),
		Err(e) if e.raw_os_error() == Some(740) => Err("管理者として動くアプリなので、ここからは起動できません。".into()),
		Err(e) => Err(format!("起動できませんでした: {e}")),
	}
}

/// モードと、そのモードが開け閉めするアプリ。
async fn switch_mode(state: &SharedState, trace: &mut Trace, mode: &str, act: bool) -> Vec<Step> {
	let loaded = match conf_path(state).await {
		Ok(path) => Conf::new_noop_probe(path).map_err(|e| e.to_string()),
		Err(reason) => Err(reason),
	};
	let conf = match loaded {
		Ok(conf) => conf,
		Err(reason) => return vec![Step::failed("mode", mode, reason)],
	};
	let Some(definition) = conf.modes.get(mode) else {
		return vec![Step::failed("mode", mode, "このモードは、いまの設定にありません。".into())];
	};
	let slot = state.read().await.runtime_mode_id.read().ok().and_then(|g| g.clone());
	let from = crate::conf::effective_runtime_mode_for_conf(&conf, slot.as_deref());
	let step = Step::new("mode", definition.display_name.as_deref().unwrap_or(mode), from != mode);
	if !step.change {
		if act {
			trace.mode.take_if(|before| before == mode);
		}
		return vec![step];
	}
	let apps = &definition.managed_apps;
	if !act {
		let mut all = vec![step];
		for (kind, ids) in [("close", &apps.stop), ("app", &apps.start)] {
			for id in ids.iter().filter(|id| !apps.leave.contains(id)) {
				match super::managed_app::lookup_spec_status(state, id).await {
					Ok((spec, status)) if status.running == (kind == "close") => add(&mut all, Step::new(kind, &spec.label, true)),
					Ok(_) => {}
					Err(_) => add(&mut all, Step::failed(kind, id, UNKNOWN.into())),
				}
			}
		}
		return all;
	}
	let Some(_guard) = try_begin_runtime_mode_transition(state).await else {
		return vec![step.end(Err("モードを切り替えている途中です。".into()))];
	};
	let outcome = match apply_runtime_mode_transition_full(state, &conf, Some(mode.into()), Some("preparation".into())).await {
		Ok(outcome) => outcome,
		Err(e) => return vec![step.end(Err(e.to_string()))],
	};
	// 元のモードへ戻ったなら、もう戻すものはない。
	trace.mode = match trace.mode.take() {
		Some(before) if before == mode => None,
		before => before.or(Some(from)),
	};
	let mut all = vec![step];
	for op in outcome.managed_reports {
		let kind = match op.op.as_str() {
			"start" => "app",
			"stop" => "close",
			_ => continue,
		};
		let name = super::managed_app::lookup_spec_status(state, &op.id).await.map_or_else(|_| op.id.clone(), |(spec, _)| spec.label);
		let detail = op.detail.unwrap_or_default();
		if !op.ok {
			let reason = match detail.as_str() {
				"not_found" => UNKNOWN,
				"stop_requires_status" => UNWATCHED,
				other => other,
			};
			add(&mut all, Step::failed(kind, &name, reason.into()));
		} else if kind == "close" {
			trace.opened.retain(|app| app.id != op.id);
			if detail != "not_running" {
				add(&mut all, Step::new(kind, &name, true));
			}
		} else if detail != "already_running" {
			trace.open(App { name: name.clone(), id: op.id, path: String::new() }, now_ms());
			add(&mut all, Step::new(kind, &name, true));
		}
	}
	all
}

async fn on_twitch(state: &SharedState, trace: &mut Trace, prep: &Preparation, act: bool) -> Vec<Step> {
	let shown = !prep.title.is_empty() || prep.category.is_some() || !prep.tags.is_empty();
	if !shown && prep.rewards_off.is_none() {
		return Vec::new();
	}
	let channel = match Channel::connect(state).await {
		Ok(channel) => channel,
		Err(reason) => return vec![Step::failed("twitch", "Twitch", reason)],
	};
	let mut all = Vec::new();
	if shown {
		all.extend(words(&channel, prep, act).await);
	}
	if let Some(off) = &prep.rewards_off {
		match channel.rewards().await {
			Ok(known) => all.extend(show_rewards(&channel, &known, |r| Some(!off.contains(&r.summary.id)), trace, act).await),
			Err(reason) => all.push(Step::failed("twitch", "Twitch", reason)),
		}
	}
	all
}

/// 題名・カテゴリー・タグ。違うものだけを、1回で送る。
async fn words(channel: &Channel, prep: &Preparation, act: bool) -> Vec<Step> {
	let now = match channel.info().await {
		Ok(now) => now,
		Err(reason) => return vec![Step::failed("twitch", "Twitch", reason)],
	};
	let mut change = Change::default();
	let mut all = Vec::new();
	if !prep.title.is_empty() {
		change.title = (prep.title != now.title).then(|| prep.title.clone());
		all.push(Step::new("title", &prep.title, change.title.is_some()));
	}
	if let Some(category) = &prep.category {
		change.category = (category.id != now.category.id).then(|| category.clone());
		all.push(Step::new("category", &category.name, change.category.is_some()));
	}
	if !prep.tags.is_empty() {
		change.tags = (!same_tags(&prep.tags, &now.tags)).then(|| prep.tags.clone());
		all.push(Step { kind: "tags", items: prep.tags.clone(), change: change.tags.is_some(), problem: None });
	}
	if act
		&& change != Change::default()
		&& let Err(reason) = channel.change(&change).await
	{
		for step in all.iter_mut().filter(|s| s.change) {
			step.problem = Some(reason.clone());
		}
	}
	all
}

/// U.N. Connect で作った報酬だけを、`want` のとおりに出したり隠したりする。`None` には触らない。
async fn show_rewards(channel: &Channel, known: &[Reward], want: impl Fn(&Reward) -> Option<bool>, trace: &mut Trace, act: bool) -> Vec<Step> {
	let mut all = Vec::new();
	for (kind, enable) in [("reward_off", false), ("reward_on", true)] {
		let turn: Vec<_> = known.iter().filter(|r| r.mine && r.summary.is_enabled != enable && want(r) == Some(enable)).collect();
		if turn.is_empty() {
			continue;
		}
		let mut step = Step { kind, items: turn.iter().map(|r| r.summary.title.clone()).collect(), change: true, problem: None };
		for reward in turn.iter().filter(|_| act) {
			let change = RewardChange { is_enabled: Some(enable), ..RewardChange::default() };
			if let Err(reason) = channel.change_reward(&reward.summary.id, &change).await {
				step.problem = Some(reason);
				break;
			}
			trace.rewards.entry(reward.summary.id.clone()).or_insert(!enable);
		}
		all.push(step);
	}
	all
}

async fn on_obs(prep: &Preparation, act: bool, started: bool) -> Option<Step> {
	if prep.scene.is_empty() {
		return None;
	}
	let until = tokio::time::Instant::now() + if act && started { OBS_WAIT } else { Duration::ZERO };
	let current = loop {
		let result = async { ObsLink::find()?.scenes().await }.await;
		if result.is_ok() || tokio::time::Instant::now() >= until {
			break result;
		}
		tokio::time::sleep(Duration::from_secs(1)).await;
	};
	Some(match current {
		// OBS も一緒に起動する支度なら、いま閉じていても困らない。
		Err(_) if !act && started => Step::new("scene", &prep.scene, true),
		Err(reason) => Step::failed("scene", &prep.scene, reason),
		Ok((names, _)) if !names.contains(&prep.scene) => Step::failed("scene", &prep.scene, "その場面は、いまの OBS にありません。".into()),
		Ok((_, now)) => {
			let step = Step::new("scene", &prep.scene, now != prep.scene);
			if !act || !step.change {
				return Some(step);
			}
			let result = async { ObsLink::find()?.show(&prep.scene).await }.await;
			step.end(result)
		}
	})
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(get_book).service(put_book).service(post_check).service(post_use).service(get_now).service(get_scenes).service(get_categories).service(get_apps);
}
