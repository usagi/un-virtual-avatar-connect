//! 配信の前と後の最初の画面。前は次の支度を選び、後は終わった配信を見て片付ける。

use super::prep::{act, changes, line, summary, working};
use super::{Dot, Item, Painter, Pen, detail, list, live, open};
use crate::i18n::Msg;
use crate::prep::{Busy, Home, Pick, PrepAct, TIDY};
use crate::state::{Action, Tab};
use unuit::Bounds;

pub(in crate::ui) fn home(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let after = s.home() == Home::After;
	let (title, sub) = match s.is_running() && !s.api.online {
		true => (Msg::LiveStartingTitle, Msg::LiveStartingSub),
		false if after => (Msg::HomeAfterTitle, Msg::HomeAfterSub),
		false if s.api.online => (Msg::HomePlanTitle, Msg::HomePlanSub),
		false => (Msg::HomePlanTitle, Msg::HomeOfflineSub),
	};
	let page = open(pt, body, s.tr(title), s.tr(sub));
	live::draw_tools(pt, body);

	let mut rows = vec![Item::Head(s.tr(Msg::NavPrepare))];
	let at = s.prep.at().filter(|_| !after);
	for (i, prep) in s.prep.drafts.iter().enumerate().filter(|(_, p)| !p.id.is_empty()) {
		let current = s.api.online && s.prep.is_current(i);
		let note = if current { s.tr(Msg::PrepIsNow).to_string() } else { summary(prep) };
		let action = act(PrepAct::Choose(i));
		rows.push(Item::Row { action, on: at == Some(i), dot: Some(if current { Dot::Good } else { Dot::Off }), title: prep.name.clone(), note });
	}
	if s.api.online {
		rows.push(Item::Row { action: act(PrepAct::New), on: false, dot: None, title: s.tr(Msg::PrepNew).into(), note: String::new() });
	}
	list(pt, page.list, &rows);
	detail(pt, page.detail, |pen| {
		if after {
			last(pen, true);
			trouble(pen);
			tidy(pen);
		} else {
			trouble(pen);
			plan(pen, at);
			last(pen, false);
		}
	})
}

/// 直す所があれば、始める前に知らせる。
fn trouble(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	let Some((title, sub)) = s.trouble().filter(|_| s.api.online) else { return };
	pen.state(Dot::Need, &title);
	pen.hint(&sub);
	if let Some(label) = live::remedy_label(s) {
		pen.buttons(&[(&label, Action::ApplyRemedy, false)]);
	}
	pen.gap(10.0);
}

fn plan(pen: &mut Pen<'_, '_>, at: Option<usize>) {
	let s = pen.pt.state;
	let Some(i) = at else {
		pen.title(s.tr(Msg::PrepEmptyTitle));
		pen.para(s.tr(Msg::PrepEmptySub));
		return;
	};
	let prep = &s.prep.drafts[i];
	pen.title(&prep.name);
	if !s.api.online {
		for text in [&prep.title, &prep.scene].into_iter().filter(|t| !t.is_empty()) {
			line(pen, Dot::Off, text, None);
		}
		pen.gap(8.0);
		if s.is_running() {
			pen.state(Dot::Off, s.tr(if s.prep.wanted.is_some() { Msg::HomeThenUse } else { Msg::LiveStartingSub }));
		} else {
			pen.buttons(&[(s.tr(Msg::HomeBegin), act(PrepAct::Begin), true)]);
			pen.hint(s.tr(Msg::HomeBeginHint));
		}
		return;
	}
	if working(pen) {
		return;
	}
	let current = s.prep.is_current(i);
	let settled = changes(pen, &prep.id, current) && current;
	let mut buttons = Vec::new();
	if !settled {
		buttons.push((s.tr(if current { Msg::PrepUseAgain } else { Msg::PrepUse }), act(PrepAct::Use), true));
	}
	buttons.push((s.tr(Msg::HomeEdit), act(PrepAct::Open(Pick::Item(i))), false));
	buttons.push((s.tr(Msg::PrepCheckAgain), act(PrepAct::Check), false));
	buttons.push((s.tr(Msg::HomeLine), act(PrepAct::Home(Home::Line)), false));
	pen.buttons(&buttons);
	pen.hint(s.tr(Msg::HomeUseHint));
}

/// 支度が変えたものを戻す。先に何が起きるかを見せる。
pub(super) fn tidy(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	let on_home = s.tab == Tab::Control;
	let shown = s.prep.outcome.as_ref().is_some_and(|o| o.id == TIDY);
	if s.can_tidy() || shown {
		if working(pen) {
			return;
		}
		changes(pen, TIDY, true);
	}
	let mut buttons = Vec::new();
	if s.can_tidy() {
		buttons.push((s.tr(Msg::TidyDo), act(PrepAct::Tidy), true));
		buttons.push((s.tr(Msg::PrepCheckAgain), act(PrepAct::Check), false));
	}
	if on_home {
		buttons.push((s.tr(Msg::HomeNext), act(PrepAct::Home(Home::Plan)), false));
	}
	if !buttons.is_empty() {
		pen.gap(4.0);
		pen.buttons(&buttons);
	}
	if s.can_tidy() {
		pen.hint(s.tr(Msg::TidyHint));
	}
}

/// 前回の配信。くわしくは「振り返り」で見る。
fn last(pen: &mut Pen<'_, '_>, first: bool) {
	let s = pen.pt.state;
	let Some(item) = s.last_stream().filter(|_| s.api.online && s.prep.busy != Busy::Using) else { return };
	let name = s.recap_name(&item.title, item.streamed);
	if first {
		pen.title(&name);
	} else {
		pen.gap(10.0);
		pen.head(s.tr(Msg::HomeLast));
		pen.para(&name);
	}
	pen.hint(&format!("{} · {}", s.recap_date(item.start), s.recap_length(item.start, item.end)));
	if let Some(recap) = s.recap.one.as_ref().filter(|r| r.id == item.id) {
		let mut sums = vec![s.tr(Msg::RecapChat).replace("{n}", &recap.chat.to_string()), s.tr(Msg::RecapSpoke).replace("{n}", &recap.spoke.to_string())];
		sums.extend(s.recap_kinds(&recap.kinds));
		pen.para(&sums.join(" · "));
		if !recap.highlights.is_empty() {
			pen.hint(&s.tr(Msg::HomeHighlights).replace("{n}", &recap.highlights.len().to_string()));
		}
	}
	pen.buttons(&[(s.tr(Msg::HomeRecap), Action::SelectTab(Tab::Recap), false)]);
}
