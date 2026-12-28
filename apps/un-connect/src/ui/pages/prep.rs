//! 「支度」— 左で支度を選び、右で中身と、選ぶと何が変わるかを見る。報酬もここで作って変える。

use super::{Dot, Item, Painter, Pen, area, detail, draw_dot, list, open, save_bar};
use crate::i18n::Msg;
use crate::prep::{App, Busy, Pick, Prep, PrepAct, PrepField, Reward, RewardForm, Will};
use crate::state::{Action, FieldId};
use unuit::Bounds;

pub(super) const fn act(act: PrepAct) -> Action {
	Action::Prep(act)
}

pub(in crate::ui) fn prepare(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let title = match s.prep_now() {
		Some(name) => s.tr(Msg::PrepTitleNow).replace("{name}", &name),
		None => s.tr(Msg::PrepTitle).to_string(),
	};
	let page = open(pt, body, &title, s.tr(Msg::PrepSub));
	if !s.api.online || s.prep.book.is_none() {
		return detail(pt, page.detail, |pen| {
			pen.title(s.tr(Msg::NavPrepare));
			if s.api.online || s.is_running() {
				pen.para(s.tr(if s.api.online { Msg::PartnerLoading } else { Msg::LiveStartingSub }));
				if let Some(reason) = &s.prep.error {
					pen.state(Dot::Need, &s.reason(reason));
				}
			} else {
				pen.para(s.tr(Msg::PrepOffline));
				pen.buttons(&[(s.tr(Msg::LiveStart), Action::StartEngine, true)]);
			}
		});
	}
	let at = s.prep.at();
	let on_rewards = s.prep.pick == Pick::Rewards;
	let on_tidy = s.prep.pick == Pick::Tidy;
	let mut rows = vec![Item::Head(s.tr(Msg::NavPrepare))];
	for (i, prep) in s.prep.drafts.iter().enumerate() {
		let current = s.prep.is_current(i);
		let name = if at == Some(i) { s.field_text(FieldId::Prep(PrepField::Name)) } else { prep.name.clone() };
		let note = if current { s.tr(Msg::PrepIsNow).to_string() } else { summary(prep) };
		rows.push(Item::Row { action: act(PrepAct::Open(Pick::Item(i))), on: at == Some(i), dot: Some(if current { Dot::Good } else { Dot::Off }), title: name, note });
	}
	rows.push(Item::Row { action: act(PrepAct::New), on: false, dot: None, title: s.tr(Msg::PrepNew).into(), note: String::new() });
	if s.can_tidy() || on_tidy {
		rows.push(Item::Row { action: act(PrepAct::Open(Pick::Tidy)), on: on_tidy, dot: None, title: s.tr(Msg::TidyDo).into(), note: s.tr(Msg::TidyNote).into() });
	}
	rows.push(Item::Head(s.tr(Msg::RewardsHead)));
	rows.push(Item::Row { action: act(PrepAct::Open(Pick::Rewards)), on: on_rewards, dot: None, title: s.tr(Msg::RewardsMake).into(), note: String::new() });
	list(pt, page.list, &rows);

	let mut region = page.detail;
	let dirty = s.prep_dirty();
	if dirty && !on_rewards && !on_tidy {
		let problem = s.prep_problem();
		let save = (problem.is_none() && !s.prep.saving).then_some((s.tr(Msg::ActionSaveIt), act(PrepAct::Save)));
		region = save_bar(pt, region, s.tr(problem.unwrap_or(Msg::UnsavedNote)), save, Some(act(PrepAct::Revert)));
	}
	detail(pt, region, |pen| match (on_rewards, at) {
		(true, _) => rewards(pen),
		_ if on_tidy => {
			pen.title(s.tr(Msg::TidyDo));
			failure(pen);
			super::home::tidy(pen);
		}
		(false, Some(i)) => preparation(pen, i, dirty),
		(false, None) => {
			pen.title(s.tr(Msg::PrepEmptyTitle));
			pen.para(s.tr(Msg::PrepEmptySub));
			failure(pen);
			pen.buttons(&[(s.tr(Msg::PrepNew), act(PrepAct::New), true)]);
		}
	})
}

pub(super) fn summary(prep: &Prep) -> String {
	let category = prep.category.as_ref().map(|c| c.name.as_str()).unwrap_or_default();
	[category, prep.title.as_str(), prep.scene.as_str()].into_iter().find(|t| !t.is_empty()).unwrap_or_default().into()
}

fn failure(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	if let Some(reason) = &s.prep.error {
		pen.state(Dot::Need, &s.reason(reason));
	}
}

fn preparation(pen: &mut Pen<'_, '_>, i: usize, dirty: bool) {
	let s = pen.pt.state;
	let prep = &s.prep.drafts[i];
	pen.title(&s.field_text(FieldId::Prep(PrepField::Name)));
	failure(pen);
	outcome(pen, i, dirty);

	pen.head(s.tr(Msg::PrepContents));
	pen.hint(s.tr(Msg::PrepContentsHint));
	pen.fields(&[(s.tr(Msg::PrepName), FieldId::Prep(PrepField::Name))]);

	pen.head("Twitch");
	let w = pen.w.min(720.0);
	pen.field(pen.x, w, s.tr(Msg::PrepTitleField), FieldId::Prep(PrepField::Title));
	pen.gap(76.0);
	pen.fields(&[(s.tr(Msg::PrepCategory), FieldId::Prep(PrepField::Category)), (s.tr(Msg::PrepTags), FieldId::Prep(PrepField::Tags))]);
	category(pen, prep);
	pen.buttons(&[(s.tr(Msg::PrepCopyNow), act(PrepAct::Copy), false)]);

	pen.head(s.tr(Msg::PrepScene));
	scenes(pen, prep);
	if !s.modes_list.is_empty() && !prep.is_mode() {
		pen.head(s.tr(Msg::PrepMode));
		let mut items = vec![(s.tr(Msg::PrepKeep), act(PrepAct::KeepMode), prep.mode.is_empty())];
		items.extend(s.modes_list.iter().enumerate().map(|(i, m)| (m.label.as_str(), act(PrepAct::Mode(i)), prep.mode == m.id)));
		pen.choices(&items);
	}

	pen.head(s.tr(Msg::PrepApps));
	pen.hint(s.tr(Msg::PrepAppsHint));
	apps(pen, prep);

	let flows = s.own_flows();
	if !flows.is_empty() {
		pen.head(s.tr(Msg::PrepFlows));
		pen.hint(s.tr(Msg::PrepFlowsHint));
		let titles: Vec<String> = flows.iter().map(|i| s.flow_title(*i)).collect();
		let items: Vec<_> = flows.iter().zip(&titles).map(|(i, t)| (t.as_str(), act(PrepAct::Flow(*i)), !prep.flows_off.contains(&s.flow_files[*i].fq))).collect();
		pen.choices(&items);
	}

	pen.head(s.tr(Msg::RewardsHead));
	pen.switch(s.tr(Msg::PrepRewards), s.tr(Msg::PrepRewardsNote), prep.rewards_off.is_some(), act(PrepAct::WithRewards));
	if let Some(off) = &prep.rewards_off {
		reward_choices(pen, off);
	}

	pen.gap(18.0);
	if prep.is_mode() {
		pen.hint(s.tr(Msg::PrepFromMode));
	} else {
		pen.buttons(&[(s.tr(Msg::PrepRemove), act(PrepAct::Remove), false)]);
	}
}

/// そろえている間は、待つ理由だけを出す。
pub(super) fn working(pen: &mut Pen<'_, '_>) -> bool {
	let s = pen.pt.state;
	let busy = s.prep.busy == Busy::Using;
	if busy {
		pen.state(Dot::Off, s.tr(Msg::PrepUsing));
		pen.hint(s.tr(Msg::PrepUsingHint));
	}
	busy
}

/// 選ぶと何が変わるか。選んだ後は、何が変わったか。もうすることが無ければ `true`。
pub(super) fn changes(pen: &mut Pen<'_, '_>, id: &str, current: bool) -> bool {
	let s = pen.pt.state;
	let tidy = id == crate::prep::TIDY;
	match s.prep.outcome.as_ref().filter(|o| o.id == id).map(|o| (o.done, &o.steps)) {
		Some((done, Ok(steps))) => {
			let bad = steps.iter().any(|step| step.problem.is_some());
			let moved = steps.iter().any(|step| step.change);
			let head = match (done, bad, moved) {
				(true, true, _) if tidy => Msg::TidyPartly,
				(true, false, _) if tidy => Msg::TidyDone,
				(false, _, true) if tidy => Msg::TidyChanges,
				(true, true, _) => Msg::PrepPartly,
				(true, false, _) => Msg::PrepReady,
				(false, _, false) if current && !tidy => Msg::PrepSame,
				(false, _, false) => Msg::PrepNothing,
				(false, ..) => Msg::PrepChanges,
			};
			if done || !moved {
				pen.state(if bad { Dot::Need } else { Dot::Good }, s.tr(head));
			} else {
				pen.head(s.tr(head));
			}
			for step in steps.iter().filter(|step| step.change || step.problem.is_some()) {
				let dot = if step.problem.is_some() { Dot::Need } else if done { Dot::Good } else { Dot::Off };
				line(pen, dot, &s.step_text(step), step.problem.as_deref());
			}
			pen.gap(16.0);
			return !moved || done && !bad;
		}
		Some((_, Err(reason))) => pen.state(Dot::Need, &s.reason(reason)),
		None if s.prep.busy == Busy::Checking => pen.state(Dot::Off, s.tr(Msg::PrepChecking)),
		None => {}
	}
	false
}

fn outcome(pen: &mut Pen<'_, '_>, i: usize, dirty: bool) {
	let s = pen.pt.state;
	if s.prep.drafts[i].id.is_empty() {
		return pen.para(s.tr(Msg::PrepSaveFirst));
	}
	if working(pen) {
		return;
	}
	if dirty {
		return pen.hint(s.tr(Msg::PrepSaveThenUse));
	}
	let current = s.prep.is_current(i);
	let settled = changes(pen, &s.prep.drafts[i].id, current) && current;
	let mut buttons = Vec::new();
	if !settled {
		buttons.push((s.tr(if current { Msg::PrepUseAgain } else { Msg::PrepUse }), act(PrepAct::Use), true));
	}
	buttons.push((s.tr(Msg::PrepCheckAgain), act(PrepAct::Check), false));
	pen.buttons(&buttons);
	pen.hint(s.tr(Msg::PrepUseHint));
}

/// 変わること1行。できない理由は、すぐ下に添える。
pub(super) fn line(pen: &mut Pen<'_, '_>, dot: Dot, text: &str, problem: Option<&str>) {
	let s = pen.pt.state;
	draw_dot(pen.pt, pen.x + 5.0, pen.y + 11.0, dot);
	let (x, w) = (pen.x, pen.w);
	(pen.x, pen.w) = (x + 20.0, w - 20.0);
	pen.lines(text, 13.5, pen.pt.p.text, 3);
	pen.gap(-4.0);
	if let Some(reason) = problem {
		pen.lines(&s.reason(reason), 12.5, pen.pt.p.warning, 3);
		pen.gap(-4.0);
	}
	(pen.x, pen.w) = (x, w);
}

fn category(pen: &mut Pen<'_, '_>, prep: &Prep) {
	let s = pen.pt.state;
	match &s.prep.found {
		Some(Ok(found)) if found.is_empty() => pen.state(Dot::Need, s.tr(Msg::PrepNoCategoryFound)),
		Some(Ok(found)) => {
			let items: Vec<_> = found
				.iter()
				.enumerate()
				.map(|(i, c)| (c.name.as_str(), act(PrepAct::Category(i)), prep.category.as_ref().is_some_and(|now| now.id == c.id)))
				.collect();
			pen.choices(&items);
		}
		Some(Err(reason)) => {
			pen.state(Dot::Need, &s.reason(reason));
			pen.buttons(&[(s.tr(Msg::PrepSearch), act(PrepAct::Search), false)]);
		}
		None if s.prep.query.is_some() => pen.hint(s.tr(Msg::PrepSearching)),
		None => pen.hint(s.tr(Msg::PrepCategoryHint)),
	}
}

fn scenes(pen: &mut Pen<'_, '_>, prep: &Prep) {
	let s = pen.pt.state;
	let mut items = vec![(s.tr(Msg::PrepKeep), act(PrepAct::KeepScene), prep.scene.is_empty())];
	let known: &[String] = match &s.prep.scenes {
		Some(Ok(scenes)) => scenes,
		_ => &[],
	};
	items.extend(known.iter().enumerate().map(|(i, name)| (name.as_str(), act(PrepAct::Scene(i)), prep.scene == *name)));
	// 読む前や、OBS から消えた場面も、選んだまま見える。
	if !prep.scene.is_empty() && !known.contains(&prep.scene) {
		items.push((prep.scene.as_str(), act(PrepAct::LoadScenes), true));
	}
	pen.choices(&items);
	if let Some(Err(reason)) = &s.prep.scenes {
		pen.state(Dot::Need, &s.reason(reason));
	}
	if !matches!(s.prep.scenes, Some(Ok(_))) {
		pen.buttons(&[(s.tr(Msg::PrepLoadScenes), act(PrepAct::LoadScenes), false)]);
	}
}

fn apps(pen: &mut Pen<'_, '_>, prep: &Prep) {
	let s = pen.pt.state;
	for (i, app) in s.api.managed_apps.iter().enumerate() {
		let does = s.known_app(i).map_or(Will::Keep, |app| prep.app_does(&app));
		app_choice(pen, &app.label, does, |will| PrepAct::KnownApp(i, will));
	}
	for (i, app) in s.own_apps(prep).iter().enumerate() {
		app_choice(pen, &app.name, prep.app_does(app), |will| PrepAct::OwnApp(i, will));
	}
	if let Some(Ok(found)) = &s.prep.apps {
		let new = |app: &&App| prep.app_does(app) == Will::Keep;
		let items: Vec<_> = found.iter().enumerate().filter(|(_, app)| new(app)).map(|(i, app)| (app.name.as_str(), act(PrepAct::AddFoundApp(i)), false)).collect();
		pen.gap(6.0);
		pen.choices(&items);
	}
	if let Some(Err(reason)) = &s.prep.apps {
		pen.state(Dot::Need, &s.reason(reason));
	}
	pen.buttons(&[(s.tr(Msg::PrepFindApps), act(PrepAct::FindApps), false)]);
}

/// アプリ1つを、開く・閉じる・変えないから選ぶ。
fn app_choice(pen: &mut Pen<'_, '_>, name: &str, does: Will, to: impl Fn(Will) -> PrepAct) {
	let s = pen.pt.state;
	pen.pt.text(pen.x, pen.y, 190.0, 38.0, 14.0, does != Will::Keep, pen.pt.p.text, name);
	let (x, w) = (pen.x, pen.w);
	(pen.x, pen.w) = (x + 200.0, w - 200.0);
	let wills = [(Msg::PrepKeep, Will::Keep), (Msg::AppOpen, Will::Open), (Msg::AppClose, Will::Close)];
	pen.choices(&wills.map(|(msg, will)| (s.tr(msg), act(to(will)), does == will)));
	(pen.x, pen.w) = (x, w);
}

/// 名前と補足、右端に小さなボタン。
fn row(pen: &mut Pen<'_, '_>, title: &str, note: &str, dot: Option<Dot>, buttons: &[(&str, Action)]) {
	let b = area(pen.x, pen.y, pen.w.min(720.0), 48.0);
	let mut end = b.right();
	for (label, action) in buttons.iter().rev() {
		let w = pen.pt.text_w(label, 13.0, true) + 28.0;
		end -= w;
		pen.pt.key_button(area(end, b.y + 7.0, w, 34.0), label, *action, false);
		end -= 8.0;
	}
	let mut x = b.x;
	if let Some(dot) = dot {
		draw_dot(pen.pt, x + 5.0, b.y + 24.0, dot);
		x += 22.0;
	}
	let w = end - x - 8.0;
	pen.pt.text(x, b.y + 4.0, w, 22.0, 14.0, true, pen.pt.p.text, title);
	pen.pt.text(x, b.y + 25.0, w, 18.0, 12.0, false, pen.pt.p.text_muted, note);
	pen.gap(52.0);
}

/// この支度で出す報酬を選ぶ。変えられるのは、ここで作った報酬だけ。
fn reward_choices(pen: &mut Pen<'_, '_>, off: &[String]) {
	let s = pen.pt.state;
	match &s.prep.rewards {
		Some(Ok(book)) => {
			let items: Vec<_> =
				book.rewards.iter().enumerate().filter(|(_, r)| r.mine).map(|(i, r)| (r.title.as_str(), act(PrepAct::ShowReward(i)), !off.contains(&r.id))).collect();
			if items.is_empty() {
				pen.hint(s.tr(Msg::RewardsNoneMine));
				pen.buttons(&[(s.tr(Msg::RewardsMake), act(PrepAct::Open(Pick::Rewards)), false)]);
			} else {
				pen.choices(&items);
			}
		}
		Some(Err(reason)) => {
			pen.state(Dot::Need, &s.reason(reason));
			pen.buttons(&[(s.tr(Msg::RewardsLoad), act(PrepAct::LoadRewards), false)]);
		}
		None if s.prep.reward_busy => pen.hint(s.tr(Msg::PartnerLoading)),
		None => pen.buttons(&[(s.tr(Msg::RewardsLoad), act(PrepAct::LoadRewards), false)]),
	}
}

fn rewards(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::RewardsMake));
	pen.para(s.tr(Msg::RewardsIntro));
	let book = match &s.prep.rewards {
		Some(Ok(book)) => book,
		Some(Err(reason)) => {
			pen.state(Dot::Need, &s.reason(reason));
			pen.buttons(&[(s.tr(Msg::RewardsLoad), act(PrepAct::LoadRewards), false), (s.tr(Msg::ToastOpenSetup), Action::SelectPartner(crate::state::Partner::Twitch), false)]);
			return;
		}
		None => return pen.hint(s.tr(Msg::PartnerLoading)),
	};
	if !book.available {
		return pen.state(Dot::Off, s.tr(Msg::RewardsUnavailable));
	}
	if !book.can_manage {
		sign_in(pen);
	}
	if let Some(reason) = &s.prep.reward_error {
		pen.state(Dot::Need, &s.reason(reason));
	}
	if let Some(form) = &s.prep.form {
		return reward_form(pen, form);
	}
	if book.can_manage {
		pen.buttons(&[(s.tr(Msg::RewardNew), act(PrepAct::NewReward), true)]);
	}
	for (mine, head) in [(true, Msg::RewardsMine), (false, Msg::RewardsOthers)] {
		let shown: Vec<_> = book.rewards.iter().enumerate().filter(|(_, r)| r.mine == mine).collect();
		if shown.is_empty() {
			continue;
		}
		pen.head(s.tr(head));
		if !mine {
			pen.hint(s.tr(Msg::RewardsOthersHint));
		}
		for (i, reward) in shown {
			reward_row(pen, i, reward, book.can_manage);
		}
	}
	pen.gap(10.0);
	pen.hint(s.tr(Msg::RewardsHint));
}

fn reward_row(pen: &mut Pen<'_, '_>, i: usize, reward: &Reward, can: bool) {
	let s = pen.pt.state;
	let (dot, state) = match (reward.is_enabled, reward.is_paused) {
		(false, _) => (Dot::Off, Msg::RewardHidden),
		(true, true) => (Dot::Off, Msg::RewardPaused),
		(true, false) => (Dot::Good, Msg::RewardShown),
	};
	let note = s.tr(Msg::RewardNote).replace("{cost}", &reward.cost.to_string()).replace("{state}", s.tr(state));
	let mut buttons = Vec::new();
	if reward.mine && can {
		buttons.push((s.tr(Msg::RewardEdit), act(PrepAct::EditReward(i))));
		if reward.is_enabled {
			buttons.push((s.tr(if reward.is_paused { Msg::RewardResume } else { Msg::RewardPause }), act(PrepAct::PauseReward(i))));
		}
		buttons.push((s.tr(if reward.is_enabled { Msg::RewardHide } else { Msg::RewardShow }), act(PrepAct::HideReward(i))));
	}
	row(pen, &reward.title, &note, Some(dot), &buttons);
}

fn reward_form(pen: &mut Pen<'_, '_>, form: &RewardForm) {
	let s = pen.pt.state;
	pen.head(s.tr(if form.id.is_some() { Msg::RewardEditHead } else { Msg::RewardNew }));
	pen.fields(&[(s.tr(Msg::RewardName), FieldId::Prep(PrepField::RewardTitle)), (s.tr(Msg::RewardCost), FieldId::Prep(PrepField::RewardCost))]);
	let w = pen.w.min(720.0);
	pen.field(pen.x, w, s.tr(Msg::RewardPrompt), FieldId::Prep(PrepField::RewardPrompt));
	pen.gap(80.0);
	pen.switch(s.tr(Msg::RewardInput), s.tr(Msg::RewardInputNote), form.input, act(PrepAct::RewardInput));
	pen.gap(6.0);
	let problem = s.reward_problem();
	if let Some(problem) = problem {
		pen.hint(s.tr(problem));
	}
	let mut buttons = Vec::new();
	if s.prep.reward_busy {
		pen.hint(s.tr(Msg::RewardSending));
	} else if problem.is_none() {
		buttons.push((s.tr(if form.id.is_some() { Msg::RewardApply } else { Msg::RewardCreate }), act(PrepAct::SaveReward), true));
	}
	buttons.push((s.tr(Msg::AskCancel), act(PrepAct::CancelReward), false));
	pen.buttons(&buttons);
}

/// 報酬を変える許可は後から増えたので、前のログインのままでは足りない。
fn sign_in(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	match &s.links.sessions[0] {
		Some(session) if session.pending => {
			pen.state(Dot::Off, &s.tr(Msg::AuthWaiting).replace("{who}", s.tr(Msg::TwitchBroadcaster)));
			pen.pt.heading(area(pen.x + 20.0, pen.y, pen.w, 44.0), 30.0, pen.pt.p.text, &session.code);
			pen.gap(50.0);
			pen.hint(s.tr(Msg::AuthCodeHint));
			pen.buttons(&[(s.tr(Msg::AuthReopen), act(PrepAct::SignIn), false)]);
		}
		_ => {
			pen.state(Dot::Need, s.tr(Msg::RewardsNeedSignIn));
			pen.hint(s.tr(Msg::RewardsNeedSignInHint));
			if let Some(reason) = &s.links.error {
				pen.state(Dot::Need, &s.reason(reason));
			}
			pen.buttons(&[(s.tr(Msg::AuthStart), act(PrepAct::SignIn), true)]);
		}
	}
}
