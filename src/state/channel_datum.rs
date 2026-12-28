use crate::state::channel_attach::{Attachment, DataSource};
use crate::{Arc, RwLock};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

/// VAC 内部チャンネルを流れる単位データ。`content` は従来どおり表示用テキスト。
/// `source` / `meta` / `attachments` は Phase 0 で追加された加算的拡張であり、既存 processor は
/// これらを読まなければ従来通り動作する。
#[derive(Debug, Deserialize, Serialize, Default, Clone)]
pub struct ChannelDatum {
	pub channel: String,
	pub content: String,
	pub flags: HashSet<String>,

	/// 由来（プロデューサ・外部イベント種別・表示用当事者名など）。未指定なら `None`。
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<DataSource>,

	/// 構造化された副情報。小さなスカラー・文字列・簡単な JSON 値を想定（重いバイナリは `attachments` へ）。
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub meta: BTreeMap<String, serde_json::Value>,

	/// 添付データ（URL / 一時ファイル / 小さなインライン / 生 JSON）。順序を保持する。
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub attachments: Vec<Attachment>,

	#[serde(deserialize_with = "deserialize_and_reset_id_counter")]
	id: u64,
	datetime: Timestamp,

	/// 元になった出来事の番号（[`vac_core::cause`]）。観測専用で、保存も AI への入力もしない。
	#[serde(skip)]
	pub cause_id: Option<u64>,
}

pub type ChannelData = VecDeque<ChannelDatum>;
pub type SharedChannelData = Arc<RwLock<ChannelData>>;

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

impl ChannelDatum {
	pub const FLAG_IS_FINAL: &'static str = "is_final";
	/// 同じchannel内で最新値だけを保持する状態観測の識別子。
	pub const META_STATE_KEY: &'static str = "state_key";
	/// 配信前セルフテストが会話AIへ観測されないための予約済み actor prefix。
	pub const PREFLIGHT_ACTOR_PREFIX: &'static str = "control.preflight:";
	/// AIの構造化streamから確定したTTS向け発話片。
	pub const FLAG_SPEECH_SEGMENT: &'static str = "speech_segment";
	/// AI service が生成した確定応答。Flowgraph AI Response ingress の境界識別に使う。
	pub const SOURCE_AI_RESPONSE: &'static str = "ai.response";
	/// AI service が確定応答から生成した発話片。Flowgraph AI Speech ingress の境界識別に使う。
	pub const SOURCE_AI_SPEECH: &'static str = "ai.speech";
	pub const DATA_URLS: &'static str = "data_urls";

	pub fn reset_id_counter(id: u64) {
		ID_COUNTER.store(id, Ordering::Relaxed);
	}

	pub fn get_last_id() -> u64 {
		ID_COUNTER.load(Ordering::Relaxed)
	}

	pub fn new(channel: String, content: String) -> Self {
		Self {
			channel,
			content,
			flags: HashSet::new(),
			source: None,
			meta: BTreeMap::new(),
			attachments: Vec::new(),
			id: ID_COUNTER.fetch_add(1, Ordering::Relaxed) + 1,
			datetime: Timestamp::now(),
			cause_id: vac_core::cause::current(),
		}
	}

	pub fn move_from(channel_datum: ChannelDatum) -> ChannelDatum {
		Self {
			channel: channel_datum.channel,
			content: channel_datum.content,
			flags: channel_datum.flags,
			source: channel_datum.source,
			meta: channel_datum.meta,
			attachments: channel_datum.attachments,
			id: ID_COUNTER.fetch_add(1, Ordering::Relaxed) + 1,
			datetime: Timestamp::now(),
			cause_id: channel_datum.cause_id,
		}
	}

	pub fn get_id(&self) -> u64 {
		self.id
	}

	pub fn get_datetime(&self) -> Timestamp {
		self.datetime
	}

	pub fn with_channel(mut self, channel: String) -> Self {
		self.channel = channel;
		self
	}

	pub fn with_content(mut self, content: String) -> Self {
		self.content = content;
		self
	}

	pub fn with_flag_if(mut self, flag: &str, condition: bool) -> Self {
		if condition {
			self.flags.insert(flag.to_string());
		}
		self
	}

	pub fn with_flag(mut self, flag: &str) -> Self {
		self.flags.insert(flag.to_string());
		self
	}

	pub fn has_flag(&self, flag: &str) -> bool {
		self.flags.contains(flag)
	}

	pub fn is_preflight_probe(&self) -> bool {
		self.source.as_ref().is_some_and(|source| source.kind == "control.preflight")
			|| self
				.meta
				.get("source_actor")
				.and_then(serde_json::Value::as_str)
				.is_some_and(|actor| actor.starts_with(Self::PREFLIGHT_ACTOR_PREFIX))
	}

	/// 由来情報を設定する。
	pub fn with_source(mut self, source: DataSource) -> Self {
		self.source = Some(source);
		self
	}

	/// meta に 1 エントリ追加する。値は `serde_json::Value` に変換可能なら何でも入る。
	pub fn with_meta<V: Into<serde_json::Value>>(mut self, key: impl Into<String>, value: V) -> Self {
		self.meta.insert(key.into(), value.into());
		self
	}

	/// meta に複数エントリをマージする（既存キーは上書き）。
	pub fn with_meta_entries<I, K, V>(mut self, entries: I) -> Self
	where
		I: IntoIterator<Item = (K, V)>,
		K: Into<String>,
		V: Into<serde_json::Value>,
	{
		for (k, v) in entries {
			self.meta.insert(k.into(), v.into());
		}
		self
	}

	/// 添付を 1 件追加する。
	pub fn with_attachment(mut self, attachment: Attachment) -> Self {
		self.attachments.push(attachment);
		self
	}

	pub fn source(&self) -> Option<&DataSource> {
		self.source.as_ref()
	}

	pub fn meta_get(&self, key: &str) -> Option<&serde_json::Value> {
		self.meta.get(key)
	}

	pub fn attachments(&self) -> &[Attachment] {
		&self.attachments
	}
}

fn deserialize_and_reset_id_counter<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
	D: serde::Deserializer<'de>,
{
	let id = u64::deserialize(deserializer)?;
	ID_COUNTER.store(id, Ordering::Relaxed);
	Ok(id)
}

// -----------------------------------------------------------------------
// Phase pi-2 batch3: serde round-trip snapshot tests for `datetime` field.
// -----------------------------------------------------------------------
//
// jiff::Timestamp serialization differs from chrono::DateTime<Utc> in the
// trailing tz spelling (`Z` vs `+00:00`). These tests pin the post-migration
// wire format (`...Z`) and verify that inbound deserialization still accepts
// both `Z` and `+HH:MM` offset suffixes (RFC3339 allows both, and some
// clients may still be emitting `+00:00`).
#[cfg(test)]
mod datetime_wire_format_tests {
	use super::*;

	fn datum_with_fixed_datetime() -> ChannelDatum {
		let mut cd = ChannelDatum {
			cause_id: None,
			channel: "main".to_string(),
			content: "hello".to_string(),
			flags: HashSet::new(),
			source: None,
			meta: BTreeMap::new(),
			attachments: Vec::new(),
			id: 0,
			datetime: "2026-04-24T12:34:56.123456789Z".parse().unwrap(),
		};
		cd.flags.insert("is_final".to_string());
		cd
	}

	#[test]
	fn preflight_actor_is_reserved_from_ai_observation() {
		let probe = ChannelDatum::new("chat-synth".into(), "test".into())
			.with_meta("source_actor", format!("{}123", ChannelDatum::PREFLIGHT_ACTOR_PREFIX));
		let regular = ChannelDatum::new("chat-synth".into(), "test".into()).with_meta("source_actor", "viewer");
		assert!(probe.is_preflight_probe());
		assert!(!regular.is_preflight_probe());
	}

	#[test]
	fn preflight_data_source_is_reserved_from_output() {
		let probe = ChannelDatum::new("ai-synth".into(), "UNVAC 字幕出力テスト".into())
			.with_source(DataSource::new("control.preflight").with_actor("gui"));
		let regular =
			ChannelDatum::new("ai-synth".into(), "通常字幕".into()).with_source(DataSource::new("flowgraph.bos").with_actor("kaltsit"));
		assert!(probe.is_preflight_probe());
		assert!(!regular.is_preflight_probe());
	}

	#[test]
	fn datetime_serializes_with_z_suffix() {
		let cd = datum_with_fixed_datetime();
		let json = serde_json::to_string(&cd).expect("serialize ChannelDatum");
		assert!(
			json.contains("\"datetime\":\"2026-04-24T12:34:56.123456789Z\""),
			"expected Z-suffixed RFC3339 datetime, got: {json}"
		);
		assert!(!json.contains("+00:00"), "datetime should not carry +00:00 after jiff migration");
	}

	#[test]
	fn datetime_roundtrip_preserves_nanoseconds() {
		let cd = datum_with_fixed_datetime();
		let json = serde_json::to_string(&cd).unwrap();
		let back: ChannelDatum = serde_json::from_str(&json).unwrap();
		assert_eq!(back.datetime, cd.datetime);
		assert_eq!(back.content, cd.content);
	}

	#[test]
	fn datetime_deserializes_plus_offset_spelling() {
		// External clients may still emit `+00:00`; jiff accepts it and normalizes.
		let raw = r#"{
   "channel":"main",
   "content":"hello",
   "flags":[],
   "id":0,
   "datetime":"2026-04-24T12:34:56.123456789+00:00"
  }"#;
		let cd: ChannelDatum = serde_json::from_str(raw).unwrap();
		let expected: Timestamp = "2026-04-24T12:34:56.123456789Z".parse().unwrap();
		assert_eq!(cd.datetime, expected);
	}

	#[test]
	fn datetime_deserializes_non_utc_offset_and_normalizes() {
		// JST +09:00 is the same instant as `Z - 9h`. jiff::Timestamp normalizes to UTC absolute.
		let raw = r#"{
   "channel":"main",
   "content":"hello",
   "flags":[],
   "id":0,
   "datetime":"2026-04-24T21:34:56.123456789+09:00"
  }"#;
		let cd: ChannelDatum = serde_json::from_str(raw).unwrap();
		let expected: Timestamp = "2026-04-24T12:34:56.123456789Z".parse().unwrap();
		assert_eq!(cd.datetime, expected);
	}
}
