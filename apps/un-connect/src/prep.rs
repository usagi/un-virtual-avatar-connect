//! 配信の支度。1つ選ぶと、題名・場面・仕組み・アプリ・報酬がそろう。報酬もここで作って変える。

use crate::backend::LogLevel;
use crate::i18n::Msg;
use crate::setup::{Api, SetupCmd};
use crate::state::{Action, AppState, FieldId, Tab};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// 起動したばかりの OBS を待つ分まで見込む。
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
	pub id: String,
	pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
	pub name: String,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub id: String,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub path: String,
}

impl App {
	fn is(&self, other: &Self) -> bool {
		self.id == other.id && self.path.eq_ignore_ascii_case(&other.path)
	}
}

/// 空の項目は「変えない」。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prep {
	pub id: String,
	pub name: String,
	pub title: String,
	pub category: Option<Category>,
	pub tags: Vec<String>,
	pub scene: String,
	pub mode: String,
	pub apps: Vec<App>,
	pub apps_close: Vec<App>,
	pub flows_off: Vec<String>,
	pub rewards_off: Option<Vec<String>>,
}

/// 設定のモードから来た支度の番号は、これで始まる。
const MODE: &str = "mode:";
/// 「片付ける」で変わることの番号。
pub const TIDY: &str = "tidy";

impl Prep {
	/// 設定のモード。消したり、別のモードに変えたりはできない。
	pub fn is_mode(&self) -> bool {
		self.id.starts_with(MODE)
	}

	pub fn app_does(&self, app: &App) -> Will {
		let has = |list: &[App]| list.iter().any(|a| a.is(app));
		if has(&self.apps) { Will::Open } else if has(&self.apps_close) { Will::Close } else { Will::Keep }
	}

	fn set_app(&mut self, app: App, will: Will) {
		self.apps.retain(|a| !a.is(&app));
		self.apps_close.retain(|a| !a.is(&app));
		match will {
			Will::Open => self.apps.push(app),
			Will::Close => self.apps_close.push(app),
			Will::Keep => {}
		}
	}
}

/// 支度にした時、そのアプリをどうするか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Will {
	Keep,
	Open,
	Close,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Book {
	pub items: Vec<Prep>,
	pub current: Option<String>,
	/// いま実際に休んでいる配線。
	pub paused: Vec<String>,
	/// 最後に選んだ支度。片付けた後も残る。
	pub last: Option<String>,
	/// 支度をそろえた時刻(ミリ秒)。
	pub since: i64,
	/// 片付けると、元へ戻るものがある。
	pub tidy: bool,
	pub revision: String,
}

/// 本体が動いていない間に見せる、保存されている支度。
pub fn stored(profile: &std::path::Path) -> Option<Book> {
	let conf = profile.join("conf.toml");
	let table = std::fs::read_to_string(&conf).ok()?.parse::<toml::Table>().ok()?;
	let mut book: Book = std::fs::read(conf.with_extension("preparations.json")).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
	for (id, mode) in table.get("modes").and_then(toml::Value::as_table).into_iter().flatten() {
		let at = format!("{MODE}{id}");
		if !book.items.iter().any(|p| p.id == at) {
			let name = mode.get("display_name").and_then(toml::Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(id);
			book.items.push(Prep { id: at, name: name.into(), mode: id.clone(), ..Prep::default() });
		}
	}
	Some(book)
}

/// 支度で変わること1つ。
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Step {
	pub kind: String,
	pub items: Vec<String>,
	pub change: bool,
	pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Reward {
	pub id: String,
	pub title: String,
	pub cost: u64,
	pub prompt: String,
	pub is_enabled: bool,
	pub is_paused: bool,
	pub is_user_input_required: bool,
	/// ここで作ったので、ここで変えられる。
	pub mine: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RewardBook {
	pub available: bool,
	pub can_manage: bool,
	pub rewards: Vec<Reward>,
}

/// 書いている途中の報酬。`id` がなければ新しく作る。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RewardForm {
	pub id: Option<String>,
	pub title: String,
	pub cost: String,
	pub prompt: String,
	pub input: bool,
}

impl RewardForm {
	fn of(reward: &Reward) -> Self {
		Self {
			id: Some(reward.id.clone()),
			title: reward.title.clone(),
			cost: reward.cost.to_string(),
			prompt: reward.prompt.clone(),
			input: reward.is_user_input_required,
		}
	}

	pub fn problem(&self) -> Option<Msg> {
		if !(1..=45).contains(&self.title.trim().chars().count()) {
			return Some(Msg::RewardNeedsName);
		}
		self.cost.trim().parse::<u64>().map_or(true, |cost| !(1..=1_000_000_000).contains(&cost)).then_some(Msg::RewardNeedsCost)
	}

	fn body(&self) -> Value {
		json!({
			"title": self.title.trim(), "cost": self.cost.trim().parse::<u64>().unwrap_or_default(),
			"prompt": self.prompt.trim(), "is_user_input_required": self.input,
		})
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
	/// いまの支度、なければ最初の支度。
	#[default]
	First,
	Item(usize),
	Rewards,
	/// 支度が変えたものを、元へ戻す。
	Tidy,
}

/// 最初の画面で見せるもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
	/// 配信の前。次の支度を選ぶ。
	Plan,
	/// 配信の後。終わった配信と片付け。
	After,
	/// 配信の最中。起きたことの線。
	Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepField {
	Name,
	Title,
	Category,
	Tags,
	RewardTitle,
	RewardCost,
	RewardPrompt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepAct {
	Open(Pick),
	New,
	Remove,
	Save,
	Revert,
	Check,
	Use,
	/// 支度が変えたものを、元へ戻す。
	Tidy,
	/// 最初の画面のまま、次の支度を選ぶ。
	Choose(usize),
	/// 本体を始め、動いたらこの支度にする。
	Begin,
	/// いまの支度の中身を開く。
	Now,
	/// 最初の画面を切り替える。
	Home(Home),
	/// いまの題名や場面を写す。
	Copy,
	Search,
	Category(usize),
	LoadScenes,
	Scene(usize),
	KeepScene,
	Mode(usize),
	KeepMode,
	FindApps,
	KnownApp(usize, Will),
	AddFoundApp(usize),
	OwnApp(usize, Will),
	Flow(usize),
	WithRewards,
	ShowReward(usize),
	LoadRewards,
	NewReward,
	EditReward(usize),
	RewardInput,
	SaveReward,
	CancelReward,
	PauseReward(usize),
	HideReward(usize),
	SignIn,
}

/// 頼み事の途中か。二重に押せないようにする。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Busy {
	#[default]
	No,
	Checking,
	Using,
}

/// 調べた、またはそろえた結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
	/// 支度の番号。片付けるなら `TIDY`。
	pub id: String,
	pub done: bool,
	pub steps: Result<Vec<Step>, String>,
}

#[derive(Default)]
pub struct PrepView {
	pub book: Option<Book>,
	/// 画面で直している中身。保存すると `book` と同じになる。
	pub drafts: Vec<Prep>,
	pub pick: Pick,
	pub busy: Busy,
	pub saving: bool,
	pub outcome: Option<Outcome>,
	pub error: Option<String>,
	/// 書いたが、まだ候補から選んでいないカテゴリー。
	pub query: Option<String>,
	pub found: Option<Result<Vec<Category>, String>>,
	pub scenes: Option<Result<Vec<String>, String>>,
	pub apps: Option<Result<Vec<App>, String>>,
	pub rewards: Option<Result<RewardBook, String>>,
	pub form: Option<RewardForm>,
	pub reward_busy: bool,
	pub reward_error: Option<String>,
	/// いま実際のモード。
	pub mode: String,
	/// 本体が動いたら、使う支度。
	pub wanted: Option<String>,
	/// 自分で選んだ、最初の画面。配信が始まるか終わるかすると忘れる。
	pub home: Option<Home>,
	/// この窓を開いてから、配信が終わった。
	pub ended: bool,
	/// 最初の画面へ、最後に出したもの。
	shown: Option<Home>,
}

#[derive(Clone, Debug)]
pub enum PrepCmd {
	Load,
	Save { revision: String, items: Vec<Prep> },
	/// 番号は支度か `TIDY`。
	Check(String),
	Use(String),
	Copy,
	Search(String),
	Scenes,
	Apps,
	Rewards,
	/// 番号がなければ、新しく作る。
	Reward(Option<String>, Value),
}

#[derive(Clone, Debug)]
pub enum PrepEvent {
	Book(Book),
	Saved(Result<Book, String>, Vec<Prep>),
	Checked(Outcome),
	Used(Outcome, Result<Book, String>),
	Copied(Result<Prep, String>),
	Found(String, Result<Vec<Category>, String>),
	Scenes(Result<Vec<String>, String>),
	Apps(Result<Vec<App>, String>),
	Rewards(Result<RewardBook, String>),
	RewardDone(Result<(), String>),
}

fn read<T: serde::de::DeserializeOwned>(value: Result<Value, String>, key: &str) -> Result<T, String> {
	let mut value = value?;
	serde_json::from_value(if key.is_empty() { value } else { value[key].take() }).map_err(|_| String::new())
}

pub fn run(api: &Api, cmd: PrepCmd, send: &impl Fn(PrepEvent)) {
	let get = |path: &str| api.patient(Method::GET, path, None, PATIENCE);
	let named = |id: &str| json!({"id": (id != TIDY).then_some(id)});
	let post = |path: &str, body: Value| api.patient(Method::POST, path, Some(&body), PATIENCE);
	send(match cmd {
		PrepCmd::Load => match read(get("preparations"), "") {
			Ok(book) => PrepEvent::Book(book),
			Err(reason) => PrepEvent::Saved(Err(reason), Vec::new()),
		},
		PrepCmd::Save { revision, items } => {
			let body = json!({"revision": revision, "items": items});
			PrepEvent::Saved(read(api.call(Method::PUT, "preparations", Some(&body)), ""), items)
		}
		PrepCmd::Check(id) => {
			let steps = read(post("preparations/check", named(&id)), "steps");
			PrepEvent::Checked(Outcome { id, done: false, steps })
		}
		PrepCmd::Use(id) => {
			let value = post("preparations/use", named(&id));
			PrepEvent::Used(Outcome { id, done: true, steps: read(value.clone(), "steps") }, read(value, ""))
		}
		PrepCmd::Copy => PrepEvent::Copied(read(get("preparations/now"), "")),
		PrepCmd::Search(query) => {
			let path = format!("preparations/categories?query={}", crate::backend::path_segment(&query));
			let found = read(get(&path), "categories");
			PrepEvent::Found(query, found)
		}
		PrepCmd::Scenes => PrepEvent::Scenes(read(get("preparations/scenes"), "scenes")),
		PrepCmd::Apps => PrepEvent::Apps(read(get("preparations/apps"), "apps")),
		PrepCmd::Rewards => PrepEvent::Rewards(read(get("rewards"), "")),
		PrepCmd::Reward(id, body) => PrepEvent::RewardDone(
			match id {
				Some(id) => api.patient(Method::PATCH, &format!("rewards/{}", crate::backend::path_segment(&id)), Some(&body), PATIENCE),
				None => post("rewards", body),
			}
			.map(|_| ()),
		),
	});
}

/// 書かれた文字からタグを取り出す。区切りと `#` は、どう書いてもよい。
pub fn split_tags(text: &str) -> Vec<String> {
	let mut tags: Vec<String> = Vec::new();
	for tag in text.split(|c: char| c.is_whitespace() || ",、，#＃".contains(c)).filter(|t| !t.is_empty()) {
		if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
			tags.push(tag.to_string());
		}
	}
	tags
}

fn bad_tags(tags: &[String]) -> bool {
	tags.len() > 10 || tags.iter().any(|t| t.chars().count() > 25 || !t.chars().all(char::is_alphanumeric))
}

impl PrepView {
	/// いま見ている支度の番号。報酬を見ているか、1つも無ければ `None`。
	pub fn at(&self) -> Option<usize> {
		match self.pick {
			Pick::Rewards | Pick::Tidy => None,
			Pick::Item(i) if i < self.drafts.len() => Some(i),
			_ => {
				let find = |id: &str| self.drafts.iter().position(|p| p.id == id);
				let book = self.book.as_ref();
				let chosen = book.filter(|b| b.current.is_some()).and_then(|_| self.current()).and_then(|now| find(&now.id));
				let last = || book.and_then(|b| b.last.as_deref()).and_then(find);
				let now = || self.current().and_then(|now| find(&now.id));
				let at = chosen.or_else(last).or_else(now);
				at.or((!self.drafts.is_empty()).then_some(0))
			}
		}
	}

	pub fn is_current(&self, i: usize) -> bool {
		self.current().zip(self.drafts.get(i)).is_some_and(|(now, draft)| now.id == draft.id)
	}

	/// いまの支度。選んでいなければ、いまのモードの支度。
	pub fn current(&self) -> Option<&Prep> {
		let book = self.book.as_ref()?;
		let find = |id: &str| book.items.iter().find(|p| p.id == id);
		// モードの支度は、配線などからモードが変われば、変わった先が「いま」になる。
		let chosen = book.current.as_deref().and_then(find).filter(|p| !p.is_mode());
		chosen.or_else(|| find(&format!("{MODE}{}", self.mode)))
	}

	/// 支度にした後で、モードが別のものに変わった。
	pub fn strayed(&self) -> bool {
		self.current().is_some_and(|now| !now.mode.is_empty() && !self.mode.is_empty() && now.mode != self.mode)
	}

	/// 戻って来た時に、最初の画面の中身を読み直す。
	pub fn forget_home(&mut self) {
		self.shown = None;
	}

	/// 調べたり、そろえたりする相手。
	fn target(&self) -> Option<String> {
		match self.pick {
			Pick::Tidy => Some(TIDY.into()),
			_ => self.at().map(|i| self.drafts[i].id.clone()).filter(|id| !id.is_empty()),
		}
	}

	pub fn rests(&self, fq: &str) -> bool {
		self.book.as_ref().is_some_and(|b| b.paused.iter().any(|p| p == fq))
	}

	fn draft(&mut self) -> Option<&mut Prep> {
		let i = self.at()?;
		self.drafts.get_mut(i)
	}

	/// 候補から選ばずに書いただけのカテゴリーがある。
	fn loose_category(&self, query: Option<&str>) -> bool {
		let name = self.at().and_then(|i| self.drafts[i].category.as_ref()).map_or("", |c| c.name.as_str());
		query.is_some_and(|q| !q.trim().is_empty() && !q.trim().eq_ignore_ascii_case(name))
	}

	pub fn commit(&mut self, field: PrepField, text: String) {
		let form = |view: &mut Self, set: &dyn Fn(&mut RewardForm, String), text| {
			if let Some(form) = &mut view.form {
				set(form, text);
			}
		};
		match field {
			PrepField::RewardTitle => form(self, &|f, t| f.title = t, text),
			PrepField::RewardCost => form(self, &|f, t| f.cost = t, text),
			PrepField::RewardPrompt => form(self, &|f, t| f.prompt = t, text),
			PrepField::Category => {
				let loose = self.loose_category(Some(&text));
				if text.trim().is_empty()
					&& let Some(draft) = self.draft()
				{
					draft.category = None;
				}
				self.query = loose.then(|| text.trim().to_string());
				if !loose {
					self.found = None;
				}
			}
			_ => {
				if let Some(draft) = self.draft() {
					put(draft, field, &text);
				}
			}
		}
	}

	fn choose_category(&mut self, category: Category) {
		(self.query, self.found) = (None, None);
		if let Some(draft) = self.draft() {
			draft.category = Some(category);
		}
	}

	/// 保存した中身を受け取る。その間に直した分は残す。
	fn take(&mut self, book: Book, sent: Option<&[Prep]>) {
		let untouched = match sent {
			Some(sent) => self.drafts == sent,
			None => self.book.as_ref().is_none_or(|old| self.drafts == old.items),
		};
		if untouched {
			self.drafts.clone_from(&book.items);
		} else {
			// いま保存した新しい分は、番号が決まった。読み直しただけの時は、並びが違うので写さない。
			for ((draft, sent), saved) in self.drafts.iter_mut().zip(sent.unwrap_or_default()).zip(&book.items) {
				if draft.id.is_empty() && sent.id.is_empty() {
					draft.id.clone_from(&saved.id);
				}
			}
		}
		self.book = Some(book);
	}

	pub fn event(&mut self, event: PrepEvent) {
		match event {
			PrepEvent::Book(book) => self.take(book, None),
			PrepEvent::Saved(result, sent) => {
				self.saving = false;
				match result {
					Ok(book) => {
						self.error = None;
						self.take(book, Some(&sent));
					}
					Err(reason) => self.error = Some(reason),
				}
			}
			PrepEvent::Checked(outcome) => {
				if self.busy == Busy::Checking {
					self.busy = Busy::No;
				}
				// 調べている間に別の支度へ移っていたら、その結果は出さない。
				if self.target().as_ref() == Some(&outcome.id) {
					self.outcome = Some(outcome);
				}
			}
			PrepEvent::Used(outcome, book) => {
				self.busy = Busy::No;
				let explained = outcome.steps.is_ok();
				self.outcome = Some(outcome);
				match book {
					Ok(book) => {
						self.error = None;
						self.take(book, None);
						// 次に調べるまで待たずに、変わったモードを出す。
						let failed = |s: &Step| s.kind == "mode" && s.problem.is_some();
						let outcome = self.outcome.as_ref().and_then(|o| Some((o.id == TIDY, o.steps.as_ref().ok()?)));
						if let Some((false, steps)) = outcome
							&& !steps.iter().any(failed)
							&& let Some(prep) = self.book.as_ref().and_then(|b| b.items.iter().find(|p| Some(&p.id) == b.current.as_ref()))
							&& !prep.mode.is_empty()
						{
							self.mode = prep.mode.clone();
						}
					}
					// 頼めなかった理由は、結果の欄に出ている。
					Err(reason) => self.error = explained.then_some(reason),
				}
			}
			PrepEvent::Copied(Ok(now)) => {
				(self.query, self.found, self.error) = (None, None, None);
				if let Some(draft) = self.draft() {
					let scene = if now.scene.is_empty() { draft.scene.clone() } else { now.scene };
					*draft = Prep { title: now.title, category: now.category, tags: now.tags, scene, ..draft.clone() };
				}
			}
			PrepEvent::Copied(Err(reason)) => self.error = Some(reason),
			PrepEvent::Found(query, found) => {
				if self.query.as_deref() != Some(query.as_str()) {
					return;
				}
				if let Ok(found) = &found
					&& let Some(exact) = found.iter().find(|c| c.name.eq_ignore_ascii_case(&query))
				{
					let exact = exact.clone();
					return self.choose_category(exact);
				}
				self.found = Some(found);
			}
			PrepEvent::Scenes(scenes) => self.scenes = Some(scenes),
			PrepEvent::Apps(apps) => self.apps = Some(apps),
			PrepEvent::Rewards(rewards) => {
				self.reward_busy = false;
				self.rewards = Some(rewards);
			}
			PrepEvent::RewardDone(result) => {
				self.reward_busy = false;
				match result {
					Ok(()) => (self.form, self.reward_error) = (None, None),
					Err(reason) => self.reward_error = Some(reason),
				}
			}
		}
	}
}

fn put(draft: &mut Prep, field: PrepField, text: &str) {
	match field {
		PrepField::Name => draft.name = text.trim().into(),
		PrepField::Title => draft.title = text.trim().into(),
		PrepField::Tags => draft.tags = split_tags(text),
		_ => {}
	}
}

impl AppState {
	pub fn prep_text(&self, field: PrepField) -> String {
		let form = |get: fn(&RewardForm) -> &String| self.prep.form.as_ref().map(|f| get(f).clone()).unwrap_or_default();
		let draft = self.prep.at().map(|i| &self.prep.drafts[i]);
		match field {
			PrepField::RewardTitle => form(|f| &f.title),
			PrepField::RewardCost => form(|f| &f.cost),
			PrepField::RewardPrompt => form(|f| &f.prompt),
			PrepField::Name => draft.map(|d| d.name.clone()).unwrap_or_default(),
			PrepField::Title => draft.map(|d| d.title.clone()).unwrap_or_default(),
			PrepField::Tags => draft.map(|d| d.tags.join(" ")).unwrap_or_default(),
			PrepField::Category => {
				self.prep.query.clone().or_else(|| draft?.category.as_ref().map(|c| c.name.clone())).unwrap_or_default()
			}
		}
	}

	/// 書いている途中の文字まで入れた、いまの下書き。
	fn typed_preps(&self) -> Vec<Prep> {
		let mut drafts = self.prep.drafts.clone();
		if let (Some(i), Some((FieldId::Prep(field), typing))) = (self.prep.at(), &self.active_field) {
			put(&mut drafts[i], *field, &typing.display().text);
		}
		drafts
	}

	pub fn prep_dirty(&self) -> bool {
		self.prep.book.as_ref().is_some_and(|book| self.typed_preps() != book.items || self.prep_loose())
	}

	fn prep_loose(&self) -> bool {
		self.prep.loose_category(Some(&self.prep_text_typed()))
	}

	fn prep_text_typed(&self) -> String {
		self.field_text(FieldId::Prep(PrepField::Category))
	}

	pub fn prep_problem(&self) -> Option<Msg> {
		let drafts = self.typed_preps();
		if drafts.iter().any(|d| !(1..=40).contains(&d.name.chars().count())) {
			return Some(Msg::PrepNeedsName);
		}
		if drafts.iter().any(|d| d.title.chars().count() > 140) {
			return Some(Msg::PrepLongTitle);
		}
		if drafts.iter().any(|d| bad_tags(&d.tags)) {
			return Some(Msg::PrepBadTags);
		}
		self.prep_loose().then_some(Msg::PrepPickCategory)
	}

	fn typed_reward(&self) -> Option<RewardForm> {
		let form = self.prep.form.as_ref()?;
		let text = |field| self.field_text(FieldId::Prep(field));
		Some(RewardForm { title: text(PrepField::RewardTitle), cost: text(PrepField::RewardCost), prompt: text(PrepField::RewardPrompt), ..form.clone() })
	}

	pub fn reward_problem(&self) -> Option<Msg> {
		self.typed_reward()?.problem()
	}

	/// 支度で動かしたり休ませたりできる仕組み。
	pub fn own_flows(&self) -> Vec<usize> {
		(0..self.flow_files.len()).filter(|i| !self.flow_files[*i].is_module && self.flow_files[*i].source_label != "example").collect()
	}

	/// 設定に登録済みのアプリ。
	pub fn known_app(&self, i: usize) -> Option<App> {
		self.api.managed_apps.get(i).map(|a| App { name: a.label.clone(), id: a.id.clone(), ..App::default() })
	}

	/// 支度に自分で足したアプリと、登録から消えたアプリ。
	pub fn own_apps(&self, prep: &Prep) -> Vec<App> {
		let known = |app: &&App| self.api.managed_apps.iter().any(|a| a.id == app.id);
		prep.apps.iter().chain(&prep.apps_close).filter(|app| !known(app)).cloned().collect()
	}

	/// いまの支度の呼び名。後からモードが変わっていれば、そう添える。
	pub fn prep_now(&self) -> Option<String> {
		let name = &self.prep.current()?.name;
		Some(if self.prep.strayed() { self.tr(Msg::PrepStrayed).replace("{name}", name) } else { name.clone() })
	}

	/// 本体の返した理由。英語の画面では、決まった言い方にする。
	pub fn reason(&self, reason: &str) -> String {
		if reason.is_empty() || !self.i18n.is_japanese() { self.tr(Msg::StageFailed).to_string() } else { reason.to_string() }
	}

	/// 「変わること」の1行。
	pub fn step_text(&self, step: &Step) -> String {
		let msg = match step.kind.as_str() {
			"app" => Msg::StepApp,
			"close" => Msg::StepClose,
			"mode" => Msg::StepMode,
			"flow_off" => Msg::StepFlowOff,
			"flow_on" => Msg::StepFlowOn,
			"title" => Msg::StepTitle,
			"category" => Msg::StepCategory,
			"tags" => Msg::StepTags,
			"scene" => Msg::StepScene,
			"reward_off" => Msg::StepRewardOff,
			"reward_on" => Msg::StepRewardOn,
			_ => return step.items.join(" "),
		};
		let items: Vec<String> = match step.kind.as_str() {
			"flow_off" | "flow_on" => step.items.iter().map(|fq| self.flow_files.iter().position(|f| f.fq == *fq).map_or(fq.clone(), |i| self.flow_title(i))).collect(),
			_ => step.items.clone(),
		};
		self.tr(msg).replace("{what}", &items.join(self.tr(Msg::ListAnd)))
	}

	fn prep_cmd(&mut self, cmd: PrepCmd) {
		if !self.preview_mode {
			self.pending_setup.push(SetupCmd::Prep(cmd));
		}
	}

	pub fn load_prep(&mut self) {
		if self.api.online {
			self.prep_cmd(PrepCmd::Load);
		}
	}

	/// 見ている支度と、いまの違いを調べる。
	fn check_prep(&mut self) {
		self.prep.outcome = None;
		let Some(id) = self.prep.target() else { return };
		if self.api.online && self.prep.busy != Busy::Using {
			self.prep.busy = Busy::Checking;
			self.prep_cmd(PrepCmd::Check(id));
		}
	}

	fn load_prep_rewards(&mut self) {
		self.prep.reward_busy = true;
		self.prep_cmd(PrepCmd::Rewards);
	}

	/// 支度の画面へ入った時。
	pub fn enter_prep(&mut self) {
		if self.api.online {
			self.load_prep();
			match self.prep.pick {
				Pick::Rewards => self.load_prep_rewards(),
				_ => self.check_prep(),
			}
		}
	}

	/// 最初の画面で見せるもの。合図の来ない人は、始めた後は線、止めれば前後の画面。
	pub fn home(&self) -> Home {
		if !self.api.online {
			return Home::Plan;
		}
		if let Some(home) = self.prep.home {
			return home;
		}
		if self.api.live || !self.api.known {
			return Home::Line;
		}
		let tidy = self.prep.book.as_ref().filter(|b| b.tidy).map(|b| b.since);
		let ended = tidy.zip(self.last_stream()).is_some_and(|(since, last)| last.end > since);
		if self.prep.ended || ended { Home::After } else { Home::Plan }
	}

	/// 最初の画面の中身が替わったら、要るものを読む。
	pub fn sync_home(&mut self) {
		let home = self.home();
		if self.tab != Tab::Control || !self.api.online || self.prep.shown == Some(home) {
			return;
		}
		self.prep.shown = Some(home);
		if home != Home::Line {
			self.tab_scroll[Self::tab_index(Tab::Control)] = 0.0;
			self.prep.pick = match (home, self.prep.pick) {
				(Home::After, _) => Pick::Tidy,
				(_, Pick::Rewards | Pick::Tidy) => Pick::First,
				(_, pick) => pick,
			};
			self.load_recaps();
			if self.prep.wanted.is_none() {
				self.enter_prep();
			}
		}
	}

	/// 配信か録画が、始まったか終わった。
	pub fn stream_changed(&mut self, live: bool) {
		(self.prep.home, self.prep.ended, self.prep.shown) = (None, !live, None);
	}

	/// 片付けるものがあり、いま片付けてよい。
	pub fn can_tidy(&self) -> bool {
		!self.api.live && self.prep.book.as_ref().is_some_and(|b| b.tidy)
	}

	/// 本体が止まっている間は、ファイルの支度を見せる。
	pub fn stored_preps(&mut self) {
		if let Some(book) = self.profile_dir.as_deref().and_then(stored).filter(|_| !self.preview_mode && !self.prep_dirty()) {
			(self.prep.book, self.prep.outcome, self.prep.shown) = (None, None, None);
			self.prep.event(PrepEvent::Book(book));
		}
	}

	pub fn prep_event(&mut self, event: PrepEvent) {
		let first = self.prep.book.is_none();
		let saved = matches!(event, PrepEvent::Saved(Ok(_), _));
		let refused = matches!(&event, PrepEvent::Saved(Err(_), sent) if !sent.is_empty());
		let reward_changed = matches!(event, PrepEvent::RewardDone(Ok(())));
		if let PrepEvent::Used(outcome, _) = &event {
			let failed = outcome.steps.as_ref().map_or(true, |s| s.iter().any(|s| s.problem.is_some()));
			let seen = self.tab == Tab::Prepare || self.tab == Tab::Control && self.home() != Home::Line;
			if !seen {
				self.toast = Some(self.tr(if failed { Msg::PrepPartly } else { Msg::PrepReady }).to_string());
				self.toast_action = failed.then(|| (self.tr(Msg::PrepSee).to_string(), Action::SelectTab(Tab::Prepare)));
			}
			if failed {
				self.push_log(LogLevel::Warn, format!("Preparation incomplete: {outcome:?}"));
			}
			self.note_outcome(outcome);
		}
		let after = matches!(&event, PrepEvent::Used(o, _) if o.id == TIDY) && self.home() == Home::After;
		self.prep.event(event);
		if after {
			// 片付けた結果を読み終えるまで、次の支度へは移らない。
			self.prep.home = Some(Home::After);
		}
		if self.prep.book.is_some()
			&& self.api.online
			&& let Some(id) = self.prep.wanted.take()
		{
			self.use_prep(id);
		}
		if saved || first && self.tab == Tab::Prepare && self.prep.pick != Pick::Rewards {
			self.check_prep();
		}
		if saved && self.active_field.is_none() {
			// 次にすること（この支度にする）は、いちばん上にある。
			self.tab_scroll[Self::tab_index(Tab::Prepare)] = 0.0;
		}
		if refused {
			// ほかで変えられていた時は、新しい中身を読めば保存し直せる。書いた分は残る。
			self.load_prep();
		}
		if reward_changed {
			self.load_prep_rewards();
			// 試し打ちなど、ほかの画面の一覧も新しくする。
			if self.links.rewards.is_some() {
				self.pending_setup.push(SetupCmd::Rewards);
			}
		}
	}

	/// できなかったことは理由ごと記録する。できた支度は、替わった時に `note_changes` が書く。
	fn note_outcome(&mut self, outcome: &Outcome) {
		let tidy = outcome.id == TIDY;
		let what = match &outcome.steps {
			Ok(steps) => steps.iter().filter_map(|s| Some(format!("{} ({})", self.step_text(s), self.reason(s.problem.as_ref()?)))).collect(),
			Err(reason) => vec![self.reason(reason)],
		};
		if !what.is_empty() {
			let name = self.prep.book.iter().flat_map(|b| &b.items).find(|p| p.id == outcome.id).map(|p| p.name.clone());
			let name = if tidy { self.tr(Msg::RecTidy).to_string() } else { name.unwrap_or_default() };
			self.note(true, &self.tr(Msg::RecPrepFailed).replace("{name}", &name).replace("{what}", &what.join(self.tr(Msg::ListAnd))));
		} else if tidy {
			self.note(false, &self.tr(Msg::RecTidied).to_string());
		}
	}

	fn use_prep(&mut self, id: String) {
		if self.prep.busy != Busy::Using {
			self.prep.busy = Busy::Using;
			self.prep_cmd(PrepCmd::Use(id));
		}
	}

	/// カテゴリーの欄を離れたら、書いた名前で探す。
	pub fn commit_prep(&mut self, field: PrepField, text: String) {
		let before = self.prep.query.clone();
		self.prep.commit(field, text);
		if field == PrepField::Category
			&& self.prep.query != before
			&& let Some(query) = self.prep.query.clone()
		{
			self.prep.found = None;
			self.prep_cmd(PrepCmd::Search(query));
		}
	}

	pub fn prep_action(&mut self, action: Action) -> bool {
		let Action::Prep(act) = action else { return false };
		match act {
			PrepAct::Open(pick) => {
				self.prep.pick = pick;
				(self.prep.query, self.prep.found, self.prep.error) = (None, None, None);
				self.tab_scroll[Self::tab_index(Tab::Prepare)] = 0.0;
				if self.tab == Tab::Prepare { self.enter_prep() } else { self.apply(Action::SelectTab(Tab::Prepare)) }
			}
			PrepAct::New => {
				// モードの支度は、いつも後ろに並ぶ。
				let at = self.prep.drafts.iter().position(Prep::is_mode).unwrap_or(self.prep.drafts.len());
				self.prep.drafts.insert(at, Prep { name: self.tr(Msg::PrepNewName).into(), ..Prep::default() });
				self.apply(Action::Prep(PrepAct::Open(Pick::Item(at))));
			}
			PrepAct::Remove => {
				if let Some(i) = self.prep.at() {
					self.prep.drafts.remove(i);
					self.apply(Action::Prep(PrepAct::Open(if self.prep.drafts.is_empty() { Pick::First } else { Pick::Item(i.min(self.prep.drafts.len() - 1)) })));
				}
			}
			PrepAct::Save => {
				if self.prep_problem().is_none()
					&& !self.prep.saving
					&& let Some(book) = &self.prep.book
				{
					let cmd = PrepCmd::Save { revision: book.revision.clone(), items: self.prep.drafts.clone() };
					self.prep.saving = !self.preview_mode;
					self.prep_cmd(cmd);
				}
			}
			PrepAct::Revert => {
				(self.active_field, self.prep.query, self.prep.found, self.prep.error) = (None, None, None, None);
				if let Some(book) = &self.prep.book {
					self.prep.drafts.clone_from(&book.items);
				}
				self.enter_prep();
			}
			PrepAct::Check => self.check_prep(),
			PrepAct::Use => {
				if let Some(id) = self.prep.target() {
					self.use_prep(id);
				}
			}
			PrepAct::Tidy => self.use_prep(TIDY.into()),
			PrepAct::Choose(i) => {
				self.prep.pick = Pick::Item(i);
				if self.api.online {
					(self.prep.home, self.prep.ended, self.prep.shown) = (Some(Home::Plan), false, Some(Home::Plan));
				}
				self.tab_scroll[Self::tab_index(Tab::Control)] = 0.0;
				self.check_prep();
			}
			PrepAct::Begin => {
				self.prep.wanted = self.prep.target();
				self.apply(Action::StartEngine);
			}
			PrepAct::Now => self.apply(Action::Prep(PrepAct::Open(Pick::First))),
			PrepAct::Home(home) => {
				(self.prep.home, self.prep.ended, self.prep.shown) = (Some(home), false, None);
				self.sync_home();
			}
			PrepAct::Copy => self.prep_cmd(PrepCmd::Copy),
			PrepAct::Search => {
				let query = self.prep_text_typed();
				if !query.trim().is_empty() {
					self.prep.query = Some(query.trim().into());
					self.prep.found = None;
					self.prep_cmd(PrepCmd::Search(query.trim().into()));
				}
			}
			PrepAct::Category(i) => {
				if let Some(Ok(found)) = &self.prep.found
					&& let Some(category) = found.get(i).cloned()
				{
					self.prep.choose_category(category);
				}
			}
			PrepAct::LoadScenes => {
				self.prep.scenes = None;
				self.prep_cmd(PrepCmd::Scenes);
			}
			PrepAct::Scene(i) => {
				if let Some(Ok(scenes)) = &self.prep.scenes
					&& let Some(scene) = scenes.get(i).cloned()
				{
					self.edit_prep(|d| d.scene = scene);
				}
			}
			PrepAct::KeepScene => self.edit_prep(|d| d.scene.clear()),
			PrepAct::Mode(i) => {
				if let Some(mode) = self.modes_list.get(i).map(|m| m.id.clone()) {
					self.edit_prep(|d| d.mode = mode);
				}
			}
			PrepAct::KeepMode => self.edit_prep(|d| d.mode.clear()),
			PrepAct::FindApps => {
				self.prep.apps = None;
				self.prep_cmd(PrepCmd::Apps);
			}
			PrepAct::KnownApp(i, will) => {
				if let Some(app) = self.known_app(i) {
					self.edit_prep(|d| d.set_app(app, will));
				}
			}
			PrepAct::AddFoundApp(i) => {
				if let Some(Ok(apps)) = &self.prep.apps
					&& let Some(app) = apps.get(i).cloned()
				{
					self.edit_prep(|d| d.set_app(app, Will::Open));
				}
			}
			PrepAct::OwnApp(i, will) => {
				let app = self.prep.at().and_then(|at| self.own_apps(&self.prep.drafts[at]).into_iter().nth(i));
				if let Some(app) = app {
					self.edit_prep(|d| d.set_app(app, will));
				}
			}
			PrepAct::Flow(i) => {
				if let Some(fq) = self.flow_files.get(i).map(|f| f.fq.clone()) {
					self.edit_prep(|d| toggle(&mut d.flows_off, fq));
				}
			}
			PrepAct::WithRewards => {
				self.edit_prep(|d| d.rewards_off = d.rewards_off.is_none().then(Vec::new));
				if self.prep.rewards.is_none() {
					self.load_prep_rewards();
				}
			}
			PrepAct::ShowReward(i) => {
				if let Some(id) = self.reward_at(i).map(|r| r.id.clone()) {
					self.edit_prep(|d| toggle(d.rewards_off.get_or_insert_default(), id));
				}
			}
			PrepAct::LoadRewards => {
				self.prep.rewards = None;
				self.load_prep_rewards();
			}
			PrepAct::NewReward => self.prep.form = Some(RewardForm { cost: "100".into(), ..RewardForm::default() }),
			PrepAct::EditReward(i) => {
				self.prep.form = self.reward_at(i).map(RewardForm::of);
				self.prep.reward_error = None;
				self.tab_scroll[Self::tab_index(Tab::Prepare)] = 0.0;
			}
			PrepAct::RewardInput => {
				if let Some(form) = &mut self.prep.form {
					form.input = !form.input;
				}
			}
			PrepAct::SaveReward => {
				if let Some(form) = self.prep.form.clone().filter(|f| f.problem().is_none()) {
					self.change_reward(form.id.clone(), form.body());
				}
			}
			PrepAct::CancelReward => (self.prep.form, self.prep.reward_error) = (None, None),
			PrepAct::PauseReward(i) => {
				if let Some((id, paused)) = self.reward_at(i).map(|r| (r.id.clone(), r.is_paused)) {
					self.change_reward(Some(id), json!({"is_paused": !paused}));
				}
			}
			PrepAct::HideReward(i) => {
				if let Some((id, shown)) = self.reward_at(i).map(|r| (r.id.clone(), r.is_enabled)) {
					self.change_reward(Some(id), json!({"is_enabled": !shown}));
				}
			}
			PrepAct::SignIn => {
				self.links.error = None;
				if !self.preview_mode {
					self.pending_setup.push(SetupCmd::AuthorizeRewards);
				}
			}
		}
		true
	}

	fn edit_prep(&mut self, change: impl FnOnce(&mut Prep)) {
		if let Some(draft) = self.prep.draft() {
			change(draft);
		}
	}

	fn reward_at(&self, i: usize) -> Option<&Reward> {
		self.prep.rewards.as_ref()?.as_ref().ok()?.rewards.get(i)
	}

	fn change_reward(&mut self, id: Option<String>, body: Value) {
		if !self.prep.reward_busy {
			self.prep.reward_busy = !self.preview_mode;
			self.prep.reward_error = None;
			self.prep_cmd(PrepCmd::Reward(id, body));
		}
	}

	/// 画面見本。`rewards` なら報酬の画面。
	pub fn sample_prep(&mut self, rewards: bool) {
		let flows: Vec<String> = self.own_flows().into_iter().take(2).map(|i| self.flow_files[i].fq.clone()).collect();
		let prep = |id: &str, name: &str, title: &str, category: &str, tags: &str, scene: &str| Prep {
			id: id.into(),
			name: name.into(),
			title: title.into(),
			category: Some(Category { id: id.into(), name: category.into() }),
			tags: split_tags(tags),
			scene: scene.into(),
			..Prep::default()
		};
		let game = Prep {
			apps: vec![App { name: "OBS Studio".into(), path: r"C:\Program Files\obs-studio\bin\64bit\obs64.exe".into(), ..App::default() }],
			flows_off: flows.clone(),
			rewards_off: Some(vec!["3".into()]),
			..prep("2", "ゲーム", "はじめての洞窟、ひとりで潜る", "Minecraft", "日本語 初見歓迎", "ゲーム画面")
		};
		let items = vec![prep("1", "雑談", "ゆるっと雑談", "Just Chatting", "日本語 雑談", "カメラ大きめ"), game, prep("3", "お絵かき", "リクエストを描く", "Art", "日本語 イラスト", "作業")];
		self.prep.event(PrepEvent::Book(Book { items, current: Some("1".into()), tidy: true, ..Book::default() }));
		self.prep.scenes = Some(Ok(["待機", "カメラ大きめ", "ゲーム画面", "作業"].map(String::from).into()));
		let step = |kind: &str, items: &[&str]| Step { kind: kind.into(), items: items.iter().map(|s| s.to_string()).collect(), change: true, problem: None };
		let flows: Vec<&str> = flows.iter().map(String::as_str).collect();
		let steps = vec![
			step("app", &["OBS Studio"]),
			step("flow_off", &flows),
			step("title", &["はじめての洞窟、ひとりで潜る"]),
			step("category", &["Minecraft"]),
			step("tags", &["日本語", "初見歓迎"]),
			step("reward_off", &["水を飲む"]),
			step("scene", &["ゲーム画面"]),
		];
		self.prep.outcome = Some(Outcome { id: "2".into(), done: false, steps: Ok(steps) });
		let reward = |id: &str, title: &str, cost, mine, on, paused| Reward {
			id: id.into(), title: title.into(), cost, mine, is_enabled: on, is_paused: paused, ..Reward::default()
		};
		self.prep.rewards = Some(Ok(RewardBook {
			available: true,
			can_manage: true,
			rewards: vec![
				reward("1", "AIに質問", 300, true, true, false),
				reward("2", "ズーム", 100, true, true, true),
				reward("3", "水を飲む", 50, true, false, false),
				reward("4", "ハイライト", 500, false, true, false),
			],
		}));
		self.prep.pick = if rewards { Pick::Rewards } else { Pick::Item(1) };
	}
}

impl AppState {
	/// 画面見本。配信の後の片付け。
	pub fn sample_tidy(&mut self) {
		let step = |kind: &str, item: &str| Step { kind: kind.into(), items: vec![item.into()], change: true, problem: None };
		let flows = self.own_flows().first().map(|i| step("flow_on", &self.flow_files[*i].fq));
		let steps = [Some(step("mode", "ふだん")), Some(step("close", "OBS Studio")), flows, Some(step("reward_on", "水を飲む"))].into_iter().flatten().collect();
		self.prep.pick = Pick::Tidy;
		self.prep.outcome = Some(Outcome { id: TIDY.into(), done: false, steps: Ok(steps) });
	}
}

fn toggle(list: &mut Vec<String>, item: String) {
	match list.iter().position(|x| *x == item) {
		Some(i) => drop(list.remove(i)),
		None => list.push(item),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn book(names: &[(&str, &str)]) -> Book {
		Book { items: names.iter().map(|(id, name)| Prep { id: (*id).into(), name: (*name).into(), ..Prep::default() }).collect(), ..Book::default() }
	}

	#[test]
	fn tags_are_read_however_they_are_written() {
		assert_eq!(split_tags("#日本語、初見歓迎, Game  game"), ["日本語", "初見歓迎", "Game"]);
		assert!(bad_tags(&split_tags("a-b")) && !bad_tags(&split_tags("スピードラン")));
	}

	#[test]
	fn reading_again_does_not_number_a_new_setup() {
		let mut view = PrepView::default();
		view.event(PrepEvent::Book(book(&[("mode:daily", "ふだん")])));
		view.drafts.insert(0, Prep { name: "新しい支度".into(), ..Prep::default() });
		view.event(PrepEvent::Book(book(&[("mode:daily", "ふだん")])));
		assert_eq!(view.drafts.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["", "mode:daily"]);
	}

	#[test]
	fn saving_gives_a_number_and_keeps_what_was_typed_meanwhile() {
		let mut view = PrepView::default();
		view.event(PrepEvent::Book(book(&[("a", "雑談")])));
		view.drafts.push(Prep { name: "ゲーム".into(), ..Prep::default() });
		let sent = view.drafts.clone();
		view.drafts[1].title = "その間に書いた".into();
		view.event(PrepEvent::Saved(Ok(book(&[("a", "雑談"), ("b", "ゲーム")])), sent));
		assert_eq!((view.drafts[1].id.as_str(), view.drafts[1].title.as_str()), ("b", "その間に書いた"));
		// 読み直しでも消えない。直していなければ、新しい中身になる。
		view.event(PrepEvent::Book(book(&[("a", "雑談"), ("b", "ゲーム")])));
		assert_eq!(view.drafts[1].title, "その間に書いた");
		view.drafts = view.book.clone().unwrap().items;
		view.event(PrepEvent::Book(book(&[("a", "おしゃべり")])));
		assert_eq!(view.drafts[0].name, "おしゃべり");
	}

	#[test]
	fn a_category_counts_only_when_picked_from_the_candidates() {
		let category = |id: &str, name: &str| Category { id: id.into(), name: name.into() };
		let mut view = PrepView::default();
		view.event(PrepEvent::Book(book(&[("a", "雑談")])));
		view.commit(PrepField::Category, "mine".into());
		assert!(view.query.is_some() && view.drafts[0].category.is_none());
		view.event(PrepEvent::Found("old".into(), Ok(vec![category("0", "old")])));
		assert!(view.found.is_none(), "an answer to an earlier question is dropped");
		view.event(PrepEvent::Found("mine".into(), Ok(vec![category("1", "Minecraft")])));
		assert!(view.drafts[0].category.is_none());
		view.commit(PrepField::Category, "minecraft".into());
		view.event(PrepEvent::Found("minecraft".into(), Ok(vec![category("1", "Minecraft")])));
		assert_eq!(view.drafts[0].category, Some(category("1", "Minecraft")));
		view.commit(PrepField::Category, " ".into());
		assert!(view.query.is_none() && view.drafts[0].category.is_none());
	}

	#[test]
	fn the_answer_for_another_preparation_is_not_shown() {
		let mut view = PrepView::default();
		view.event(PrepEvent::Book(book(&[("a", "雑談"), ("b", "ゲーム")])));
		view.pick = Pick::Item(1);
		view.event(PrepEvent::Checked(Outcome { id: "a".into(), done: false, steps: Ok(Vec::new()) }));
		assert!(view.outcome.is_none());
		view.event(PrepEvent::Checked(Outcome { id: "b".into(), done: false, steps: Ok(Vec::new()) }));
		assert!(view.outcome.is_some());
	}

	#[test]
	fn a_mode_is_one_of_the_preparations() {
		let mut view = PrepView { mode: "live".into(), ..PrepView::default() };
		let items = vec![
			Prep { id: "a".into(), name: "雑談".into(), mode: "live".into(), ..Prep::default() },
			Prep { id: "mode:live".into(), name: "配信本番".into(), mode: "live".into(), ..Prep::default() },
			Prep { id: "mode:daily".into(), name: "ふだん".into(), mode: "daily".into(), ..Prep::default() },
		];
		view.event(PrepEvent::Book(Book { items, ..Book::default() }));
		let name = |view: &PrepView| view.current().unwrap().name.clone();
		assert_eq!((name(&view).as_str(), view.at(), view.strayed()), ("配信本番", Some(1), false));
		// 選んだ支度は残り、後から変わったモードを添える。モードの支度は、変わった先になる。
		view.book.as_mut().unwrap().current = Some("a".into());
		view.mode = "daily".into();
		assert_eq!((name(&view).as_str(), view.strayed()), ("雑談", true));
		view.book.as_mut().unwrap().current = Some("mode:live".into());
		assert_eq!((name(&view).as_str(), view.strayed()), ("ふだん", false));
		// 片付けた後は、いつもの支度を先に勧める。
		(view.book.as_mut().unwrap().current, view.book.as_mut().unwrap().last) = (None, Some("a".into()));
		assert_eq!((name(&view).as_str(), view.at()), ("ふだん", Some(0)));
	}

	#[test]
	fn an_app_is_opened_or_closed_but_never_both() {
		let app = App { name: "OBS".into(), id: "obs".into(), ..App::default() };
		let mut prep = Prep::default();
		for will in [Will::Open, Will::Close, Will::Keep] {
			prep.set_app(app.clone(), will);
			assert_eq!((prep.app_does(&app), prep.apps.len() + prep.apps_close.len()), (will, usize::from(will != Will::Keep)));
		}
	}

	#[test]
	fn saved_preparations_are_read_without_the_engine() {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(dir.path().join("conf.toml"), "[modes.live]\ndisplay_name = \"配信本番\"\n[modes.daily]\n").unwrap();
		std::fs::write(dir.path().join("conf.preparations.json"), r#"{"version":1,"current":"a","paused":[],"items":[{"id":"a","name":"雑談"}],"trace":{"opened_at":1}}"#).unwrap();
		let names: Vec<String> = stored(dir.path()).unwrap().items.into_iter().map(|p| p.name).collect();
		assert_eq!(names, ["雑談", "daily", "配信本番"]);
	}

	/// 配信の前・最中・後で、最初の画面が替わる。
	#[test]
	fn home_follows_the_stream() {
		let mut s = AppState::preview_sample(Tab::Control, crate::theme::ThemePreference::AnnularEclipse, "ja-JP");
		s.sample_prep(false);
		(s.api.known, s.api.live, s.prep.home) = (true, false, None);
		assert_eq!(s.home(), Home::Plan);
		s.api.live = true;
		s.stream_changed(true);
		assert!(s.home() == Home::Line && !s.can_tidy());
		s.api.live = false;
		s.stream_changed(false);
		assert!(s.home() == Home::After && s.can_tidy());
		s.prep_event(PrepEvent::Used(Outcome { id: TIDY.into(), done: true, steps: Ok(Vec::new()) }, Ok(book(&[("a", "雑談")]))));
		assert_eq!(s.home(), Home::After, "the result stays until the next step");
		s.prep_action(Action::Prep(PrepAct::Home(Home::Plan)));
		assert_eq!(s.home(), Home::Plan);
		// 合図が来ないなら、始めた後は線。
		(s.api.known, s.prep.home) = (false, None);
		assert_eq!(s.home(), Home::Line);
		s.api.online = false;
		assert_eq!(s.home(), Home::Plan);
	}

	#[test]
	fn a_reward_needs_a_name_and_points() {
		let form = |title: &str, cost: &str| RewardForm { title: title.into(), cost: cost.into(), ..RewardForm::default() }.problem();
		assert_eq!(form(" ", "1"), Some(Msg::RewardNeedsName));
		assert_eq!(form("ズーム", "0"), Some(Msg::RewardNeedsCost));
		assert_eq!(form("ズーム", " 100 "), None);
	}
}
