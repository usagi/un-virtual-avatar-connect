//! 読み方の辞書。まちがって読まれる言葉と、正しい読み方。
//!
//! 同じ言葉の行が重なれば、本体は優先度の高い物、同じなら新しい物を読む。
//! 直す時は行を書き換えずに足すので、チャットや配線から覚えた物と同じく、前の読みへ戻せる。
//! 書く直前に読み直し、ほかで変わっていれば本体が断る。

use crate::backend::path_segment;
use crate::setup::Api;
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::HashMap;

const COLUMNS: [&str; 11] =
	["reading", "surface", "part_of_speech", "comment", "priority", "is_locked", "enabled", "by", "created_at", "expires_at", "tags"];
/// 本体が、言葉を探す決まりとして扱う行の印。
const PATTERN: &str = "正規表現";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
	pub surface: String,
	pub reading: String,
	/// 辞書を作った人が、変えられないようにした行。
	pub locked: bool,
	pub pattern: bool,
	/// いまの読みをやめた時に、読まれることになる読み方。
	pub before: Option<String>,
	/// この言葉の、変えられる行のすべて。読まれる順に並ぶ。優先度・期限・覚えた人まで含み、消した後にそのまま戻す。
	pub rows: Vec<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordBook {
	/// 言葉を足す先。まだ無ければ `None`。
	pub key: Option<String>,
	/// 辞書を通らない読み上げ先の数。
	pub unconnected: usize,
	pub words: Vec<Word>,
}

#[derive(Clone, Debug)]
pub enum WordCmd {
	Load,
	Save { surface: String, reading: String, label: String },
	Remove(Word),
	Restore(Word),
	/// いまの読みをやめて、前の読みにする。
	Back(Word),
	/// 足した仕組みの読み上げも、辞書を通るようにする。
	Connect { label: String },
}

#[derive(Clone, Debug)]
pub enum WordEvent {
	Book(WordBook),
	Saved(String, String),
	Removed(Word),
	/// 本体が配線のファイルを書き換えた。
	Rewired,
	Failed(String),
}

/// 画面が持つ、辞書のいまの姿。
#[derive(Default)]
pub struct Words {
	pub book: Option<WordBook>,
	pub surface: String,
	pub reading: String,
	pub saving: bool,
	pub removed: Option<Word>,
	/// 最後に覚えた言葉。声で確かめる時に読む。
	pub learned: String,
	/// 「配信」の出来事から、読みを直している。
	pub fixing: bool,
	pub error: Option<String>,
}

/// 1行に収める。貼り付けた改行やタブで、辞書の形を壊さない。
pub fn tidy(text: &str) -> String {
	text.split(|c: char| c.is_control()).collect::<Vec<_>>().join(" ").trim().to_string()
}

pub fn run(api: &Api, cmd: WordCmd, send: &impl Fn(WordEvent)) {
	let result = match cmd {
		WordCmd::Load => Ok(None),
		WordCmd::Save { surface, reading, label } => save(api, &surface, &reading, &label, send).map(|()| Some(WordEvent::Saved(surface, reading))),
		WordCmd::Remove(word) => drop_rows(api, &word.rows).map(|()| Some(WordEvent::Removed(word))),
		WordCmd::Back(word) => {
			let (reading, rows) = (word.before.clone().unwrap_or_default(), word.rows.iter().take_while(|r| r["reading"].as_str() != word.before.as_deref()));
			drop_rows(api, &rows.cloned().collect::<Vec<_>>()).map(|()| Some(WordEvent::Saved(word.surface, reading)))
		}
		WordCmd::Restore(word) => restore(api, &word).map(|()| Some(WordEvent::Saved(word.surface, word.reading))),
		WordCmd::Connect { label } => ensure(api, &label, send).map(|_| None),
	};
	match load(api) {
		Ok(book) => send(WordEvent::Book(book)),
		Err(reason) if result.is_ok() => send(WordEvent::Failed(reason)),
		Err(_) => {}
	}
	match result {
		Ok(Some(event)) => send(event),
		Ok(None) => {}
		Err(reason) => send(WordEvent::Failed(reason)),
	}
}

fn load(api: &Api) -> Result<WordBook, String> {
	let speech = api.call(Method::GET, "dictionary/speech", None)?;
	let key = speech["chosen"].as_str().map(str::to_string);
	let words = match &key {
		Some(key) => parse_words(&api.call(Method::GET, &format!("table/{}", path_segment(key)), None)?, &now()),
		None => Vec::new(),
	};
	Ok(WordBook { key, unconnected: speech["unconnected"].as_array().map_or(0, Vec::len), words })
}

/// 本体が行に書くのと同じ形の、いまの時刻。
fn now() -> String {
	stamp(jiff::Timestamp::now())
}

fn stamp(at: jiff::Timestamp) -> String {
	at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
	row[key].as_str().unwrap_or_default()
}

fn flag(row: &Value, key: &str) -> Option<bool> {
	row[key].as_bool().or_else(|| row[key].as_str().map(|s| s.eq_ignore_ascii_case("true")))
}

fn priority(row: &Value) -> i64 {
	row["priority"].as_i64().or_else(|| row["priority"].as_str()?.parse().ok()).unwrap_or(0)
}

/// いま使われている、(行番号, 行)。読まれる順は本体の `CompiledDictionary` と同じ。
fn used_rows(table: &Value, now: &str) -> Vec<(u64, Value)> {
	let time = |s: &str| s.parse::<jiff::Timestamp>().ok();
	let gone = |row: &Value| time(text(row, "expires_at")).zip(time(now)).is_some_and(|(end, now)| end <= now);
	let mut rows: Vec<(u64, Value)> = table["rows"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|row| Some((row["row_index"].as_u64()?, row["values"].clone())))
		.filter(|(_, row)| !text(row, "surface").is_empty() && flag(row, "enabled").unwrap_or(true) && !gone(row))
		.collect();
	rows.sort_by(|(ia, a), (ib, b)| {
		priority(b).cmp(&priority(a)).then_with(|| text(b, "created_at").cmp(text(a, "created_at"))).then(ia.cmp(ib))
	});
	rows
}

/// 言葉ごとに1つ。並びは、辞書に初めて書かれた順。
fn parse_words(table: &Value, now: &str) -> Vec<Word> {
	let mut words: Vec<(u64, Word)> = Vec::new();
	let mut at: HashMap<String, usize> = HashMap::new();
	for (index, row) in used_rows(table, now) {
		let pattern = text(&row, "part_of_speech") == PATTERN;
		let locked = flag(&row, "is_locked").unwrap_or(false);
		let (surface, reading) = (text(&row, "surface").to_string(), text(&row, "reading").to_string());
		if let Some((first, word)) = at.get(&surface).filter(|_| !pattern).and_then(|i| words.get_mut(*i)) {
			*first = index.min(*first);
			if word.before.is_none() && reading != word.reading {
				word.before = Some(reading);
			}
			if !locked {
				word.rows.push(row);
			}
			continue;
		}
		if !pattern {
			at.insert(surface.clone(), words.len());
		}
		words.push((index, Word { surface, reading, locked, pattern, before: None, rows: if locked { Vec::new() } else { vec![row] } }));
	}
	words.sort_by_key(|(first, _)| *first);
	words.into_iter().map(|(_, word)| word).collect()
}

/// いまの行より後に読まれない、新しい行の時刻と優先度。
fn newer_than(row: Option<&Value>, now: String) -> (String, i64) {
	let Some(row) = row else { return (now, 0) };
	let (last, rank) = (text(row, "created_at"), priority(row));
	if now.as_str() > last {
		return (now, rank);
	}
	// 同じ秒のうちに直した。本体は秒までしか見ないので、1秒進める。
	match last.parse::<jiff::Timestamp>().map(|t| stamp(t + jiff::SignedDuration::from_secs(1))) {
		Ok(next) if next.as_str() > last => (next, rank),
		_ => (now, rank + 1),
	}
}

fn ensure(api: &Api, label: &str, send: &impl Fn(WordEvent)) -> Result<String, String> {
	let done = api.call(Method::POST, "dictionary/speech", Some(&json!({"label": label})))?;
	if done["connected"].as_u64().unwrap_or(0) > 0 {
		send(WordEvent::Rewired);
	}
	let skipped = done["skipped"].as_array().and_then(|s| s.first()).and_then(|s| s["reason"].as_str());
	if let Some(reason) = skipped {
		return Err(reason.to_string());
	}
	done["key"].as_str().map(str::to_string).ok_or_else(String::new)
}

fn save(api: &Api, surface: &str, reading: &str, label: &str, send: &impl Fn(WordEvent)) -> Result<(), String> {
	// 初めての言葉なら、辞書を作って読み上げにつなぐ。あとから外した接続は、勝手に戻さない。
	let speech = api.call(Method::GET, "dictionary/speech", None)?;
	let key = match speech["chosen"].as_str() {
		Some(key) => key.to_string(),
		None => ensure(api, label, send)?,
	};
	let path = format!("table/{}", path_segment(&key));
	let table = api.call(Method::GET, &path, None)?;
	let hash = table["content_hash"].as_str().unwrap_or_default();
	let rows = used_rows(&table, &now());
	let last = rows.iter().map(|(_, row)| row).find(|r| text(r, "surface") == surface && text(r, "part_of_speech") != PATTERN);
	if last.is_some_and(|r| text(r, "reading") == reading) {
		return Ok(());
	}
	let (created_at, priority) = newer_than(last, now());
	let row = json!({
		"reading": reading, "surface": surface, "part_of_speech": "名詞", "comment": "", "priority": priority, "is_locked": false,
		"enabled": true, "by": "un-connect", "created_at": created_at,
	});
	if table["columns"].as_array().is_none_or(Vec::is_empty) {
		return api.call_if(Method::PUT, &path, &json!({"columns": COLUMNS, "rows": [row]}), hash).map(drop);
	}
	api.call_if(Method::POST, &format!("{path}/entry"), &json!({"values": row}), hash).map(drop)
}

/// 行を1つずつ消す。番号は消すたびに変わるので、毎回読み直して同じ中身の行を探す。
fn drop_rows(api: &Api, rows: &[Value]) -> Result<(), String> {
	let path = chosen_table(api)?;
	for row in rows {
		let table = api.call(Method::GET, &path, None)?;
		let same = |r: &&Value| r["values"] == *row;
		let Some(index) = table["rows"].as_array().into_iter().flatten().find(same).and_then(|r| r["row_index"].as_u64()) else { continue };
		api.call_if(Method::DELETE, &format!("{path}/entry/{index}"), &Value::Null, text(&table, "content_hash"))?;
	}
	Ok(())
}

/// 消した行を、元の順に戻す。
fn restore(api: &Api, word: &Word) -> Result<(), String> {
	let path = chosen_table(api)?;
	for row in &word.rows {
		let table = api.call(Method::GET, &path, None)?;
		api.call_if(Method::POST, &format!("{path}/entry"), &json!({"values": row}), text(&table, "content_hash"))?;
	}
	Ok(())
}

fn chosen_table(api: &Api) -> Result<String, String> {
	let speech = api.call(Method::GET, "dictionary/speech", None)?;
	Ok(format!("table/{}", path_segment(speech["chosen"].as_str().unwrap_or_default())))
}

/// 文の中から、読み間違えそうな言葉を拾う。漢字・カタカナ・英数字の、それぞれのまとまり。
pub fn candidates(text: &str) -> Vec<String> {
	let kind = |c: char| match c {
		'々' | '〆' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => 1,
		'ァ'..='ヺ' | 'ー' | 'ｦ'..='ﾟ' => 2,
		c if c.is_alphanumeric() && !('ぁ'..='ゟ').contains(&c) => 3,
		'\'' | '-' | '_' | '.' => 4,
		_ => 0,
	};
	let mut found: Vec<String> = Vec::new();
	let (mut word, mut last) = (String::new(), 0);
	for c in text.chars().chain([' ']) {
		let this = match kind(c) {
			// 記号は、英数字の間にある時だけ言葉の一部。
			4 if last == 3 => 3,
			4 => 0,
			k => k,
		};
		if this != last {
			let whole = word.trim_end_matches(['\'', '-', '_', '.']).to_string();
			word.clear();
			if last != 0 && !whole.is_empty() && !whole.chars().all(|c| c.is_ascii_digit()) && !found.contains(&whole) {
				found.push(whole);
			}
		}
		if this != 0 {
			word.push(c);
		}
		last = this;
	}
	found
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_words_in_use_are_listed_and_keep_their_row() {
		let row = |i: u64, values: Value| json!({"row_index": i, "values": values});
		let table = json!({"rows": [
			row(0, json!({"surface": "UN", "reading": "ゆーえぬ", "enabled": true})),
			row(1, json!({"surface": "古い", "reading": "ふるい", "enabled": "false"})),
			row(2, json!({"surface": "[0-9]+", "reading": "数字", "part_of_speech": "正規表現", "is_locked": "true"})),
			row(3, json!({"surface": "", "reading": "空"})),
		]});
		let words = parse_words(&table, "2026-12-27T00:00:00Z");
		assert_eq!(words.iter().map(|w| w.surface.as_str()).collect::<Vec<_>>(), ["UN", "[0-9]+"]);
		assert!(words[1].locked && words[1].pattern && !words[0].locked);
		assert_eq!(words[0].rows[0]["reading"], "ゆーえぬ", "the whole row can be put back");
		assert_eq!(tidy(" U\tN\r\n"), "U N");
	}

	#[test]
	fn the_reading_in_use_is_the_one_the_engine_picks_and_the_one_before_is_known() {
		let row = |i: u64, reading: &str, rank: i64, at: &str| {
			json!({"row_index": i, "values": {"surface": "UN", "reading": reading, "priority": rank, "created_at": at, "enabled": true}})
		};
		let table = json!({"rows": [
			row(0, "いち", 0, "2026-12-01T00:00:00Z"),
			row(1, "さん", 0, "2026-12-03T00:00:00Z"),
			row(2, "に", 0, "2026-12-02T00:00:00Z"),
			row(3, "さん", 0, "2026-12-02T12:00:00Z"),
		]});
		let words = parse_words(&table, "2026-12-27T00:00:00Z");
		assert_eq!(words.len(), 1);
		assert_eq!((words[0].reading.as_str(), words[0].before.as_deref()), ("さん", Some("に")));
		assert_eq!(words[0].rows.iter().map(|r| r["reading"].as_str().unwrap()).collect::<Vec<_>>(), ["さん", "さん", "に", "いち"]);

		let ranked = json!({"rows": [row(0, "強い", 5, "2026-12-01T00:00:00Z"), row(1, "新しい", 0, "2026-12-09T00:00:00Z")]});
		assert_eq!(parse_words(&ranked, "2026-12-27T00:00:00Z")[0].reading, "強い");
	}

	#[test]
	fn a_new_reading_always_wins_over_the_last_one() {
		let last = |at: &str| json!({"created_at": at, "priority": 2});
		let now = || "2026-12-27T10:00:00Z".to_string();
		assert_eq!(newer_than(None, now()), (now(), 0));
		assert_eq!(newer_than(Some(&last("2026-12-26T00:00:00Z")), now()), (now(), 2));
		assert_eq!(newer_than(Some(&last("2026-12-27T10:00:00Z")), now()), ("2026-12-27T10:00:01Z".into(), 2));
		assert_eq!(newer_than(Some(&last("2026-12-27T19:00:00+09:00")), now()).1, 3, "written in another zone");
	}

	#[test]
	fn words_worth_fixing_are_picked_out_of_a_sentence() {
		assert_eq!(candidates("すず: UN-Connectの神回だった、初見です!123"), ["UN-Connect", "神回", "初見"]);
		assert_eq!(candidates("ヴァロラントでAce."), ["ヴァロラント", "Ace"]);
		assert!(candidates("こんばんは").is_empty());
	}
}
