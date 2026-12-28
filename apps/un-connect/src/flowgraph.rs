//! Lossless `toml_edit`-backed Flowgraph document & profile loader for `U.N. Connect`.
//!
//! Never destroys comments, key ordering, `[meta].library_uses`, `[graph]`, `[[enums]]`,
//! `[[types]]`, `[[groups]]`, `[[instances]]`, or CRLF/LF endings on save.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Formatted, Item, Table, Value};
use unuit_flow::{
	ConnectCheck, EdgeStyle, FlowEdge, FlowGroup, FlowNode, FlowPort, FlowScene, NodeKind, PortKind, PortSide,
	estimate_node_size, parse_hex_color,
};

#[derive(Clone, Debug, Default)]
pub struct CatalogPort {
	pub name: String,
	pub label: String,
	pub is_exec: bool,
	pub ty: String,
	/// 1つの入口に、何本でもつなげる。
	pub multi: bool,
}

impl CatalogPort {
	/// 本体が内側で使う接点。人がつなぐ物ではない。
	fn internal(&self) -> bool {
		self.name.starts_with("__")
	}
}

/// ノードに書いておける値。
#[derive(Clone, Debug, Default)]
pub struct CatalogProp {
	pub name: String,
	pub label: String,
	pub ty: String,
	pub default: serde_json::Value,
	pub description: String,
	pub choices: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogEntry {
	pub title: String,
	/// 本体での名前。表示名を読み替えても、こちらでも探せる。
	pub original_title: String,
	pub category: String,
	pub description: String,
	pub effect_class: String,
	pub control_triggerable: bool,
	pub inputs: Vec<CatalogPort>,
	pub outputs: Vec<CatalogPort>,
	pub properties: Vec<CatalogProp>,
}

pub type Catalog = HashMap<String, CatalogEntry>;

/// 本体の `/flowgraph/node-catalog` か、同梱の一覧を読む。
pub fn parse_catalog(json: &serde_json::Value) -> Option<Catalog> {
	use serde_json::Value as Json;
	let items = json.as_array().or_else(|| json.get("specs").and_then(Json::as_array))?;
	let text = |v: &Json, key: &str| v.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
	let list = |v: &Json, key: &str| v.get(key).and_then(Json::as_array).cloned().unwrap_or_default();
	let words = |v: &Json, key: &str| list(v, key).iter().filter_map(|w| w.as_str().map(str::to_string)).collect::<Vec<_>>();
	let ports = |item: &Json, key: &str| {
		list(item, key)
			.iter()
			.map(|p| CatalogPort {
				name: text(p, "name"),
				label: text(p, "label"),
				is_exec: p.get("is_exec").and_then(Json::as_bool).unwrap_or(false),
				ty: text(p, "ty"),
				multi: p.get("multi").and_then(Json::as_bool).unwrap_or(false),
			})
			.filter(|p| !p.internal())
			.collect::<Vec<_>>()
	};
	let catalog: Catalog = items
		.iter()
		.filter(|item| !text(item, "feature").is_empty())
		.map(|item| {
			let title = text(item, "title");
			let description = Some(text(item, "description")).filter(|d| !d.ends_with("Node literal")).unwrap_or_default();
			let entry = CatalogEntry {
				original_title: title.clone(),
				title,
				category: text(item, "category"),
				description,
				effect_class: text(item, "effect_class"),
				control_triggerable: item.get("control_triggerable").and_then(Json::as_bool).unwrap_or(false),
				inputs: ports(item, "inputs"),
				outputs: ports(item, "outputs"),
				properties: list(item, "properties")
					.iter()
					.map(|p| CatalogProp {
						name: text(p, "name"),
						label: text(p, "label"),
						ty: text(p, "ty"),
						default: p.get("default").cloned().unwrap_or_default(),
						description: text(p, "description"),
						choices: words(p, "choices"),
					})
					.collect(),
			};
			(text(item, "feature"), entry)
		})
		.collect();
	(!catalog.is_empty()).then_some(catalog)
}

/// 本体が動いていない間に使う一覧。本体の登録から作られ、本体の検査で食い違いを見つける。
pub fn bundled_catalog() -> Catalog {
	let json = serde_json::from_str(include_str!("../assets/node-catalog.json")).unwrap_or_default();
	parse_catalog(&json).unwrap_or_default()
}

/// 表示名を、使う言語に合わせる。
pub fn localize_catalog(catalog: &mut Catalog, japanese: bool) {
	for (feature, entry) in catalog {
		let name = crate::node_names::node_ja(feature).filter(|_| japanese);
		entry.title = name.map_or_else(|| entry.original_title.clone(), str::to_string);
	}
}

/// 本体が配線を受け付けなかった理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowProblem {
	pub fq: String,
	pub node: String,
	pub text: String,
}

/// 診断のうち、配線が動かない原因だけを読む。
pub fn parse_problems(json: &serde_json::Value) -> Vec<FlowProblem> {
	let root = json.get("root_dir").and_then(serde_json::Value::as_str).unwrap_or_default();
	let plain = |path: &str| path.replace('\\', "/").trim_start_matches("//?/").to_string();
	let root = plain(root);
	json.get("diagnostics")
		.and_then(serde_json::Value::as_array)
		.into_iter()
		.flatten()
		.filter(|d| d.get("severity").and_then(serde_json::Value::as_str) == Some("error"))
		.map(|d| {
			let text = |key: &str| d.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
			let file = plain(&text("file"));
			let inside = file.strip_prefix(&root).unwrap_or(&file).trim_start_matches('/');
			let node = text("node");
			let (from_node, node) = match node.rsplit_once("::") {
				Some((fq, node)) => (fq.to_string(), node.to_string()),
				None => (String::new(), node),
			};
			let fq = inside.strip_suffix(".flowgraph.toml").map_or(from_node, str::to_string);
			FlowProblem { fq, node, text: text("message") }
		})
		.collect()
}

/// Optional runtime overlays (activity pulses, inactive exec nodes, diagnostics) projected onto the scene
/// without ever altering the underlying `.flowgraph.toml` schema.
#[derive(Clone, Debug, Default)]
pub struct SceneOverlay {
	pub inactive_nodes: HashSet<String>,
	pub node_warnings: HashMap<String, String>,
	pub node_pulses: HashMap<String, f32>,
	pub names: SceneNames,
	pub flows: std::sync::Arc<FlowMap>,
}

/// 図の中に出す言葉。
#[derive(Clone, Debug, Default)]
pub struct SceneNames {
	pub unknown: String,
	/// 線の先のノードが、見つからない。
	pub gone: String,
	pub japanese: bool,
}

impl SceneNames {
	fn port(&self, port: &CatalogPort) -> String {
		crate::node_names::port_ja(&port.label).filter(|_| self.japanese).map_or_else(|| port.label.clone(), str::to_string)
	}
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct FlowFileEntry {
	pub fq: String,
	pub path: PathBuf,
	pub is_module: bool,
	pub source_label: String,
}

#[derive(Clone, Debug)]
pub struct LocalFlowDoc {
	pub fq: String,
	pub path: PathBuf,
	doc: DocumentMut,
	original_toml: String,
	dirty: bool,
	prefer_crlf: bool,
	/// まだファイルになっていない。保存するまで、本体は知らない。
	draft: bool,
	undo_stack: Vec<String>,
	redo_stack: Vec<String>,
}

/// ノードにつながる口。ほかの配線のノードは「配線::ノード」で呼ぶ。
type End = (String, String);

/// 外への線を描くために覚えておく、1つの配線の要点。
#[derive(Clone, Debug, Default)]
pub struct FlowSketch {
	pub title: String,
	/// ノードと、その種類。
	nodes: HashMap<String, String>,
	/// ほかの配線へ続く線。
	leaving: Vec<(End, End)>,
}

/// 配線の名前と、その要点。
pub type FlowMap = BTreeMap<String, FlowSketch>;

/// `flows` は (配線の名前, 題名, 中身)。
pub fn sketch(flows: &[(String, String, String)]) -> FlowMap {
	let mut map: FlowMap = flows.iter().map(|(fq, title, _)| (fq.clone(), FlowSketch { title: title.clone(), ..FlowSketch::default() })).collect();
	let known: HashSet<String> = map.keys().cloned().collect();
	for (fq, _, raw) in flows {
		let (Ok(doc), Some(sketch)) = (raw.parse::<toml::Table>(), map.get_mut(fq)) else { continue };
		let list = |key: &str| doc.get(key).and_then(toml::Value::as_array).into_iter().flatten();
		let text = |t: &toml::Value, key: &str| t.get(key).and_then(toml::Value::as_str).map(str::to_string);
		sketch.nodes = list("nodes").filter_map(|n| Some((text(n, "id")?, text(n, "feature")?))).collect();
		sketch.leaving = list("edges")
			.filter_map(|e| {
				let full = |raw: String| {
					let (path, node, port) = parse_port_ref_simple(&raw)?;
					Some((format!("{}::{node}", path.map_or_else(|| fq.clone(), |p| resolve_flow(&p, fq, &known))), port))
				};
				let (from, to) = (full(text(e, "from")?)?, full(text(e, "to")?)?);
				let away = |end: &End| end.0.rsplit_once("::").is_some_and(|(at, _)| at != fq);
				(away(&from) || away(&to)).then_some((from, to))
			})
			.collect();
	}
	map
}

/// 線に書かれた行き先を、配線の名前へ直す。本体の `resolve_fq_ref` と同じ決まり。
fn resolve_flow(path: &str, here: &str, known: &HashSet<String>) -> String {
	let mut parts: Vec<&str> = Vec::new();
	if path.starts_with('.') {
		parts.extend(here.split('/'));
		parts.pop();
	}
	for part in path.split('/') {
		match part {
			"" | "." => {}
			".." => drop(parts.pop()),
			part => parts.push(part),
		}
	}
	let name = parts.join("/");
	let main = if name.is_empty() { "main".to_string() } else { format!("{name}/main") };
	if !known.contains(&name) && known.contains(&main) { main } else { name }
}

/// 線の片側。ほかの配線のノードは、同じ名前の手元のノードと取り違えないよう、行き先ごと名前にする。
fn end_of(raw: &str) -> Option<End> {
	let (path, node, port) = parse_port_ref_simple(raw)?;
	Some((path.map_or_else(|| node.clone(), |p| format!("{p}::{node}")), port))
}

/// 空の配線。
fn blank_flow(title: &str) -> String {
	format!("[meta]\ntitle = {}\n", Value::from(title))
}

/// `fq` に番号を付けた、まだ使われていない名前。同じフォルダーに置けば、相対の行き先がそのまま通る。
pub fn free_name(root: &Path, fq: &str) -> (String, PathBuf) {
	(2..)
		.map(|n| format!("{fq}-{n}"))
		.map(|name| (name.clone(), root.join(format!("{name}.flowgraph.toml"))))
		.find(|(_, path)| !path.exists())
		.expect("unbounded names")
}

impl LocalFlowDoc {
	pub fn load(fq: impl Into<String>, path: &Path) -> Result<Self, String> {
		let raw = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
		Self::parse(fq, path.to_path_buf(), &raw)
	}

	pub fn parse(fq: impl Into<String>, path: PathBuf, raw: &str) -> Result<Self, String> {
		let doc = raw.parse::<DocumentMut>().map_err(|e| format!("toml_edit parse: {e}"))?;
		let crlf = raw.matches("\r\n").count();
		let lf = raw.matches('\n').count().saturating_sub(crlf);
		Ok(Self {
			fq: fq.into(),
			path,
			doc,
			original_toml: raw.to_string(),
			dirty: false,
			prefer_crlf: crlf > 0 && lf == 0,
			draft: false,
			undo_stack: Vec::new(),
			redo_stack: Vec::new(),
		})
	}

	/// まだファイルのない配線。`source` があれば、その写しに `title` を付ける。写しは、そのままでも保存できる。
	pub fn draft(fq: String, path: PathBuf, title: &str, source: Option<&str>) -> Result<Self, String> {
		let mut new = Self::parse(fq, path, source.unwrap_or(&blank_flow(title)))?;
		if source.is_some() {
			new.set_title(title);
			new.undo_stack.clear();
			new.original_toml.clear();
		}
		new.draft = true;
		Ok(new)
	}

	pub fn is_draft(&self) -> bool {
		self.draft
	}

	pub fn is_dirty(&self) -> bool {
		self.dirty
	}

	/// `[meta]` に書かれた題名。
	pub fn title(&self) -> &str {
		self.doc.get("meta").and_then(Item::as_table_like).and_then(|t| t.get("title")).and_then(Item::as_str).unwrap_or_default().trim()
	}

	pub fn set_title(&mut self, title: &str) -> bool {
		if title.is_empty() || title == self.title() {
			return false;
		}
		self.snapshot_for_undo();
		let meta = self.doc.entry("meta").or_insert_with(|| Item::Table(Table::new()));
		let Some(meta) = meta.as_table_like_mut() else { return false };
		let mut value = Value::from(title);
		if let Some(old) = meta.get("title").and_then(Item::as_value) {
			*value.decor_mut() = old.decor().clone();
		}
		meta.insert("title", Item::Value(value));
		self.dirty = true;
		true
	}

	pub fn can_undo(&self) -> bool {
		!self.undo_stack.is_empty()
	}

	pub fn can_redo(&self) -> bool {
		!self.redo_stack.is_empty()
	}

	#[allow(dead_code)]
	pub fn description(&self) -> Option<String> {
		self.doc
			.get("meta")
			.and_then(Item::as_table_like)
			.and_then(|t| t.get("description"))
			.and_then(Item::as_str)
			.map(str::to_string)
	}

	#[cfg(test)]
	pub fn node_count(&self) -> usize {
		self.doc.get("nodes").and_then(Item::as_array_of_tables).map_or(0, |a| a.len())
	}

	#[cfg(test)]
	pub fn edge_count(&self) -> usize {
		self.doc.get("edges").and_then(Item::as_array_of_tables).map_or(0, |a| a.len())
	}

	#[cfg(test)]
	pub fn group_count(&self) -> usize {
		self.doc.get("groups").and_then(Item::as_array_of_tables).map_or(0, |a| a.len())
	}

	#[allow(dead_code)]
	pub fn instance_count(&self) -> usize {
		self.doc.get("instances").and_then(Item::as_array_of_tables).map_or(0, |a| a.len())
	}

	fn snapshot_for_undo(&mut self) {
		self.undo_stack.push(self.render_toml());
		if self.undo_stack.len() > 40 {
			self.undo_stack.remove(0);
		}
		self.redo_stack.clear();
	}

	pub fn render_toml(&self) -> String {
		if !self.dirty {
			return self.original_toml.clone();
		}
		let rendered = self.doc.to_string();
		if self.prefer_crlf {
			rendered.replace("\r\n", "\n").replace('\n', "\r\n")
		} else {
			rendered
		}
	}

	/// 開いた時（か最後に保存した時）の中身。ほかで変わっていないかを、これで確かめる。
	pub fn saved_text(&self) -> &str {
		&self.original_toml
	}

	/// `text` が保存された。待っている間に進めた編集は、未保存のまま残す。
	pub fn mark_saved(&mut self, text: String) {
		self.dirty = self.render_toml() != text;
		self.original_toml = text;
		self.draft = false;
	}

	/// 本体が動いていない時の保存。ほかで変わっていれば書かずに `Ok(false)`。
	pub fn save_offline(&mut self, overwrite: bool) -> Result<bool, String> {
		let out = self.render_toml();
		toml::from_str::<toml::Value>(&out).map_err(|e| e.to_string())?;
		if self.draft {
			let write = || -> std::io::Result<()> {
				std::fs::create_dir_all(self.path.parent().unwrap_or(Path::new(".")))?;
				// 同じ名前の配線がいつの間にかあっても、上書きしない。
				std::io::Write::write_all(&mut std::fs::File::create_new(&self.path)?, out.as_bytes())
			};
			write().map_err(|e| format!("{}: {e}", self.path.display()))?;
			self.mark_saved(out);
			return Ok(true);
		}
		let on_disk = std::fs::read_to_string(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
		if on_disk != self.original_toml && !overwrite {
			return Ok(false);
		}
		// 途中で止まっても、元のファイルを壊さない。
		let part = self.path.with_extension("toml.part");
		std::fs::write(&part, &out).and_then(|()| std::fs::rename(&part, &self.path)).map_err(|e| {
			let _ = std::fs::remove_file(&part);
			format!("{}: {e}", self.path.display())
		})?;
		self.mark_saved(out);
		Ok(true)
	}

	pub fn undo(&mut self) -> bool {
		let Some(prev) = self.undo_stack.pop() else {
			return false;
		};
		self.redo_stack.push(self.render_toml());
		if let Ok(parsed) = prev.parse::<DocumentMut>() {
			self.doc = parsed;
			self.dirty = prev != self.original_toml;
			return true;
		}
		false
	}

	pub fn redo(&mut self) -> bool {
		let Some(next) = self.redo_stack.pop() else {
			return false;
		};
		self.undo_stack.push(self.render_toml());
		if let Ok(parsed) = next.parse::<DocumentMut>() {
			self.doc = parsed;
			self.dirty = next != self.original_toml;
			return true;
		}
		false
	}

	pub fn commit_node_moves(&mut self, moves: &[(String, [f32; 2])]) -> bool {
		if moves.is_empty() {
			return false;
		}
		self.snapshot_for_undo();
		let mut changed = false;
		for (id, pos) in moves {
			let p = [pos[0] as f64, pos[1] as f64];
			if set_array_table_pos(&mut self.doc, "nodes", id, p)
				|| set_array_table_pos(&mut self.doc, "instances", id, p)
			{
				changed = true;
			}
		}
		if changed {
			self.dirty = true;
		} else {
			let _ = self.undo_stack.pop();
		}
		changed
	}

	/// 直前の変更と同じ一手として、置き場所を書く。元に戻す時は一緒に戻る。
	pub fn place_with_last_change(&mut self, places: &BTreeMap<String, [f32; 2]>) {
		for (id, pos) in places {
			let p = pos.map(f64::from);
			let _ = set_array_table_pos(&mut self.doc, "nodes", id, p) || set_array_table_pos(&mut self.doc, "instances", id, p);
		}
	}

	pub fn add_node(&mut self, preferred_id: &str, feature: &str, pos: [f32; 2]) -> Option<String> {
		let mut existing = HashSet::new();
		for key in ["nodes", "instances"] {
			if let Some(aot) = self.doc.get(key).and_then(Item::as_array_of_tables) {
				for tbl in aot.iter() {
					if let Some(id) = tbl.get("id").and_then(Item::as_str) {
						existing.insert(id.to_string());
					}
				}
			}
		}
		let mut final_id = preferred_id.to_string();
		if existing.contains(&final_id) {
			let mut n = 2usize;
			while existing.contains(&format!("{preferred_id}_{n}")) {
				n += 1;
			}
			final_id = format!("{preferred_id}_{n}");
		}
		self.snapshot_for_undo();
		let mut tbl = Table::new();
		tbl.insert("id", Item::Value(Value::from(final_id.as_str())));
		tbl.insert("feature", Item::Value(Value::from(feature)));
		let mut arr = Array::new();
		arr.push_formatted(Value::Float(Formatted::new(f64::from(pos[0].round()))));
		arr.push_formatted(Value::Float(Formatted::new(f64::from(pos[1].round()))));
		tbl.insert("position", Item::Value(Value::Array(arr)));
		let entry = self
			.doc
			.entry("nodes")
			.or_insert_with(|| Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
		if let Some(aot) = entry.as_array_of_tables_mut() {
			aot.push(tbl);
			self.dirty = true;
			Some(final_id)
		} else {
			let _ = self.undo_stack.pop();
			None
		}
	}

	pub fn disconnect_port(&mut self, node_id: &str, port: &str, side: PortSide) -> bool {
		let target_ref = format!("{node_id}:{port}");
		let legacy_ref = format!("{node_id}.{port}");
		let key = match side {
			PortSide::Output => "from",
			PortSide::Input => "to",
		};
		let any_match = self
			.doc
			.get("edges")
			.and_then(Item::as_array_of_tables)
			.is_some_and(|aot| {
				aot.iter().any(|t| {
					let raw = t.get(key).and_then(Item::as_str).unwrap_or("");
					raw == target_ref || raw == legacy_ref
				})
			});
		if !any_match {
			return false;
		}
		self.snapshot_for_undo();
		if let Some(aot) = self.doc.get_mut("edges").and_then(Item::as_array_of_tables_mut) {
			let mut idx = 0usize;
			while idx < aot.len() {
				let raw = aot.get(idx).and_then(|t| t.get(key)).and_then(Item::as_str).unwrap_or("");
				if raw == target_ref || raw == legacy_ref {
					aot.remove(idx);
				} else {
					idx += 1;
				}
			}
		}
		self.dirty = true;
		true
	}

	pub fn add_group(&mut self, label: &str, node_ids: &[String], color_hex: &str) -> Option<String> {
		if node_ids.is_empty() {
			return None;
		}
		let mut existing = HashSet::new();
		if let Some(aot) = self.doc.get("groups").and_then(Item::as_array_of_tables) {
			for t in aot.iter() {
				if let Some(id) = t.get("id").and_then(Item::as_str) {
					existing.insert(id.to_string());
				}
			}
		}
		let mut idx = existing.len() + 1;
		let gid = loop {
			let cand = format!("group_{idx}");
			if !existing.contains(&cand) {
				break cand;
			}
			idx += 1;
		};
		self.snapshot_for_undo();
		let mut tbl = Table::new();
		tbl.insert("id", Item::Value(Value::from(gid.as_str())));
		tbl.insert("label", Item::Value(Value::from(label)));
		let mut arr = Array::new();
		for id in node_ids {
			arr.push(id.as_str());
		}
		tbl.insert("node_ids", Item::Value(Value::Array(arr)));
		tbl.insert("color", Item::Value(Value::from(color_hex)));
		let entry = self
			.doc
			.entry("groups")
			.or_insert_with(|| Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
		if let Some(aot) = entry.as_array_of_tables_mut() {
			aot.push(tbl);
			self.dirty = true;
			Some(gid)
		} else {
			let _ = self.undo_stack.pop();
			None
		}
	}

	pub fn set_node_property(&mut self, node_id: &str, key: &str, ty: &str, text: &str) -> Result<bool, String> {
		let parsed_val = typed_value(ty, text).ok_or("type")?;
		self.snapshot_for_undo();
		let mut updated = false;
		if let Some(aot) = self.doc.get_mut("nodes").and_then(Item::as_array_of_tables_mut) {
			for tbl in aot.iter_mut() {
				if tbl.get("id").and_then(Item::as_str) == Some(node_id) {
					let props = tbl.entry("properties").or_insert_with(|| Item::Table(Table::new()));
					if let Some(pt) = props.as_table_like_mut() {
						if let Some(existing) = pt.get_mut(key) {
							if let Some(ev) = existing.as_value_mut() {
								let decor = ev.decor().clone();
								*ev = parsed_val;
								*ev.decor_mut() = decor;
							} else {
								*existing = Item::Value(parsed_val);
							}
						} else {
							pt.insert(key, Item::Value(parsed_val));
						}
						updated = true;
						break;
					}
				}
			}
		}
		if updated {
			self.dirty = true;
			Ok(true)
		} else {
			let _ = self.undo_stack.pop();
			Ok(false)
		}
	}

	/// 線をつなぐ。`single` なら、その入口の前の線と入れ替える。
	pub fn add_edge(&mut self, from_node: &str, from_port: &str, to_node: &str, to_port: &str, single: bool) -> bool {
		let from = format!("{from_node}:{from_port}");
		let to = format!("{to_node}:{to_port}");
		if let Some(edges) = self.doc.get("edges").and_then(Item::as_array_of_tables) {
			if edges.iter().any(|t| t.get("from").and_then(Item::as_str) == Some(&from) && t.get("to").and_then(Item::as_str) == Some(&to)) {
				return false;
			}
		}
		self.snapshot_for_undo();
		if single {
			self.free_input(to_node, to_port);
		}
		let mut tbl = Table::new();
		tbl.insert("from", Item::Value(Value::from(from.as_str())));
		tbl.insert("to", Item::Value(Value::from(to.as_str())));
		let arr = self
			.doc
			.entry("edges")
			.or_insert_with(|| Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
		if let Some(aot) = arr.as_array_of_tables_mut() {
			aot.push(tbl);
			self.dirty = true;
			true
		} else {
			let _ = self.undo_stack.pop();
			false
		}
	}

	pub fn delete_items(&mut self, node_ids: &[String], edge_ids: &[String]) -> bool {
		if node_ids.is_empty() && edge_ids.is_empty() {
			return false;
		}
		self.snapshot_for_undo();
		let node_set: HashSet<&str> = node_ids.iter().map(String::as_str).collect();
		let edge_idx_set: HashSet<usize> = edge_ids
			.iter()
			.filter_map(|id| id.strip_prefix("e-").and_then(|s| s.parse::<usize>().ok()))
			.collect();
		let mut changed = false;

		if !node_set.is_empty() {
			if let Some(aot) = self.doc.get_mut("nodes").and_then(Item::as_array_of_tables_mut) {
				let mut idx = 0;
				while idx < aot.len() {
					let remove = aot
						.get(idx)
						.and_then(|t| t.get("id"))
						.and_then(Item::as_str)
						.is_some_and(|id| node_set.contains(id));
					if remove {
						aot.remove(idx);
						changed = true;
					} else {
						idx += 1;
					}
				}
			}
		}

		if let Some(aot) = self.doc.get_mut("edges").and_then(Item::as_array_of_tables_mut) {
			let mut orig_idx = 0usize;
			let mut idx = 0usize;
			while idx < aot.len() {
				let from = aot.get(idx).and_then(|t| t.get("from")).and_then(Item::as_str).unwrap_or("");
				let to = aot.get(idx).and_then(|t| t.get("to")).and_then(Item::as_str).unwrap_or("");
				// ほかの配線の、同じ名前のノードへの線は残す。
				let [fn_id, tn_id] = [from, to].map(|raw| end_of(raw).map(|(n, _)| n).unwrap_or_default());
				let remove = edge_idx_set.contains(&orig_idx)
					|| node_set.contains(fn_id.as_str())
					|| node_set.contains(tn_id.as_str());
				orig_idx += 1;
				if remove {
					aot.remove(idx);
					changed = true;
				} else {
					idx += 1;
				}
			}
		}

		if changed {
			self.dirty = true;
		} else {
			let _ = self.undo_stack.pop();
		}
		changed
	}

	fn node_table(&self, node_id: &str) -> Option<&Table> {
		let nodes = self.doc.get("nodes")?.as_array_of_tables()?;
		nodes.iter().find(|t| t.get("id").and_then(Item::as_str) == Some(node_id))
	}

	/// ノードの中を開く時の、配線の名前。
	pub fn opens(&self, node_id: &str, flows: &FlowMap) -> Option<String> {
		let known = flows.keys().cloned().collect();
		match node_id.rsplit_once("::") {
			Some((path, _)) => Some(resolve_flow(path, &self.fq, &known)),
			None => self.node_feature(node_id),
		}
	}

	pub fn node_feature(&self, node_id: &str) -> Option<String> {
		if let Some(node) = self.node_table(node_id) {
			return node.get("feature").and_then(Item::as_str).map(str::to_string);
		}
		let instances = self.doc.get("instances")?.as_array_of_tables()?;
		let found = instances.iter().find(|t| t.get("id").and_then(Item::as_str) == Some(node_id))?;
		found.get("graph").and_then(Item::as_str).map(str::to_string)
	}

	/// ノードに書ける値。まだ書かれていない物も、既定の値で並べる。
	pub fn prop_rows(&self, node_id: &str, catalog: &Catalog) -> Vec<PropRow> {
		let Some(node) = self.node_table(node_id) else { return Vec::new() };
		let written = node.get("properties").and_then(Item::as_table_like);
		let read = |key: &str| {
			written.and_then(|t| t.get(key)).map(|item| match item.as_str() {
				Some(text) => text.to_string(),
				None => item.to_string().trim().to_string(),
			})
		};
		let spec = node.get("feature").and_then(Item::as_str).and_then(|f| catalog.get(f));
		let mut rows: Vec<PropRow> = spec
			.into_iter()
			.flat_map(|entry| &entry.properties)
			.map(|p| {
				let text = read(&p.name);
				PropRow {
					node: node_id.to_string(),
					key: p.name.clone(),
					label: p.label.clone(),
					ty: p.ty.clone(),
					note: p.description.clone(),
					choices: p.choices.clone(),
					is_set: text.is_some(),
					text: text.unwrap_or_else(|| json_text(&p.default)),
				}
			})
			.collect();
		// 本体の一覧にない値も、隠さずに出す。
		for (key, item) in written.into_iter().flat_map(|t| t.iter()) {
			if rows.iter().all(|r| r.key != key) {
				let ty = match item.as_value() {
					Some(Value::String(_)) => "string",
					Some(Value::Integer(_)) => "int",
					Some(Value::Float(_)) => "float",
					Some(Value::Boolean(_)) => "bool",
					_ => "json",
				};
				let text = read(key).unwrap_or_default();
				rows.push(PropRow { node: node_id.to_string(), key: key.into(), label: key.into(), ty: ty.into(), note: String::new(), choices: Vec::new(), text, is_set: true });
			}
		}
		rows
	}

	/// 1本しか入らない入口に、いまつながっている線を外す。元に戻す時は、つなぎ替えと一緒に戻る。
	fn free_input(&mut self, node: &str, port: &str) {
		let refs = [format!("{node}:{port}"), format!("{node}.{port}")];
		if let Some(edges) = self.doc.get_mut("edges").and_then(Item::as_array_of_tables_mut) {
			edges.retain(|t| !refs.iter().any(|r| t.get("to").and_then(Item::as_str) == Some(r)));
		}
	}

	#[cfg(test)]
	fn to_scene(&self, profile_root: Option<&Path>, catalog: &Catalog) -> FlowScene {
		self.to_scene_with_overlay(profile_root, catalog, &SceneOverlay::default())
	}

	pub fn to_scene_with_overlay(
		&self,
		profile_root: Option<&Path>,
		catalog: &Catalog,
		overlay: &SceneOverlay,
	) -> FlowScene {
		let names = &overlay.names;
		let mut nodes: Vec<FlowNode> = Vec::new();
		let mut node_indices: HashMap<String, usize> = HashMap::new();
		let mut port_kinds: HashMap<(String, String, PortSide), PortKind> = HashMap::new();
		let mut port_types: HashMap<(String, String, PortSide), String> = HashMap::new();

		let raw_edges: Vec<(String, String, bool)> = self
			.doc
			.get("edges")
			.and_then(Item::as_array_of_tables)
			.into_iter()
			.flat_map(|aot| aot.iter())
			.filter_map(|t| {
				let from = t.get("from")?.as_str()?;
				let to = t.get("to")?.as_str()?;
				let portal = parse_port_ref_simple(from).is_some_and(|(fq, _, _)| fq.is_some())
					|| parse_port_ref_simple(to).is_some_and(|(fq, _, _)| fq.is_some());
				Some((from.to_string(), to.to_string(), portal))
			})
			.collect();

		// Pre-collect ports referenced by edges so offline graphs render every socket accurately.
		let mut inferred_out: BTreeMap<String, Vec<String>> = BTreeMap::new();
		let mut inferred_in: BTreeMap<String, Vec<String>> = BTreeMap::new();
		for (from, to, _) in &raw_edges {
			if let Some((n, p)) = end_of(from) {
				let list = inferred_out.entry(n).or_default();
				if !list.contains(&p) {
					list.push(p);
				}
			}
			if let Some((n, p)) = end_of(to) {
				let list = inferred_in.entry(n).or_default();
				if !list.contains(&p) {
					list.push(p);
				}
			}
		}

		if let Some(aot) = self.doc.get("nodes").and_then(Item::as_array_of_tables) {
			for tbl in aot.iter() {
				let Some(id) = tbl.get("id").and_then(Item::as_str) else { continue };
				let feature = tbl.get("feature").and_then(Item::as_str).unwrap_or("unknown");
				let pos = read_pos(tbl);
				let cat = catalog.get(feature);
				let title = cat
					.map(|c| c.title.clone())
					.unwrap_or_else(|| humanize_feature(feature));
				let mut fn_ = FlowNode::new(id, title, short_feature(feature), pos.unwrap_or([0.0, 0.0]));

				let effect = cat
					.map(|c| c.effect_class.as_str())
					.unwrap_or_else(|| infer_effect_class(feature));
				fn_.header_color = Some(category_header_color(feature, effect));
				fn_.can_trigger = cat.is_some_and(|c| c.control_triggerable);
				// 本体は「配線の名前::ノード」で呼ぶ。
				let full = format!("{}::{id}", self.fq);
				fn_.active = !overlay.inactive_nodes.contains(&full);
				if cat.is_none() {
					fn_.warning = Some(names.unknown.clone());
				}
				if let Some(&pulse) = overlay.node_pulses.get(id) {
					fn_.live_pulse = pulse.clamp(0.0, 1.0);
					fn_.live_activity = pulse > 0.2;
				}
				if let Some(warn) = overlay.node_warnings.get(&full) {
					fn_.warning = Some(warn.clone());
				}
				fn_.body_preview = tbl.get("properties").and_then(Item::as_table_like).and_then(property_preview);

				if let Some(c) = cat {
					for p in &c.inputs {
						let kind = port_kind_from_str(&p.ty, p.is_exec);
						port_kinds.insert((id.to_string(), p.name.clone(), PortSide::Input), kind);
						port_types.insert((id.to_string(), p.name.clone(), PortSide::Input), p.ty.clone());
						let mut fp = FlowPort::new(&p.name, names.port(p), PortSide::Input, kind).with_type_label(p.ty.clone());
						if let Some(col) = port_type_color(&p.name, Some(&p.ty), kind) {
							fp = fp.with_color(col);
						}
						fn_.inputs.push(fp);
					}
					for p in &c.outputs {
						let kind = port_kind_from_str(&p.ty, p.is_exec);
						port_kinds.insert((id.to_string(), p.name.clone(), PortSide::Output), kind);
						port_types.insert((id.to_string(), p.name.clone(), PortSide::Output), p.ty.clone());
						let mut fp = FlowPort::new(&p.name, names.port(p), PortSide::Output, kind).with_type_label(p.ty.clone());
						if let Some(col) = port_type_color(&p.name, Some(&p.ty), kind) {
							fp = fp.with_color(col);
						}
						fn_.outputs.push(fp);
					}
					// Keep any extra edge-referenced ports visible even when catalog is minimal.
					if let Some(ins) = inferred_in.get(id) {
						for p in ins {
							if !fn_.inputs.iter().any(|existing| &existing.name == p) {
								let kind = infer_port_kind(p);
								let ty = infer_port_type(p, kind);
								port_kinds.insert((id.to_string(), p.clone(), PortSide::Input), kind);
								port_types.insert((id.to_string(), p.clone(), PortSide::Input), ty.to_string());
								let mut fp = FlowPort::new(p, p, PortSide::Input, kind).with_type_label(ty);
								if let Some(col) = port_type_color(p, Some(ty), kind) {
									fp = fp.with_color(col);
								}
								fn_.inputs.push(fp);
							}
						}
					}
					if let Some(outs) = inferred_out.get(id) {
						for p in outs {
							if !fn_.outputs.iter().any(|existing| &existing.name == p) {
								let kind = infer_port_kind(p);
								let ty = infer_port_type(p, kind);
								port_kinds.insert((id.to_string(), p.clone(), PortSide::Output), kind);
								port_types.insert((id.to_string(), p.clone(), PortSide::Output), ty.to_string());
								let mut fp = FlowPort::new(p, p, PortSide::Output, kind).with_type_label(ty);
								if let Some(col) = port_type_color(p, Some(ty), kind) {
									fp = fp.with_color(col);
								}
								fn_.outputs.push(fp);
							}
						}
					}
				} else {
					if let Some(ins) = inferred_in.get(id) {
						for p in ins {
							let kind = infer_port_kind(p);
							let ty = infer_port_type(p, kind);
							port_kinds.insert((id.to_string(), p.clone(), PortSide::Input), kind);
							port_types.insert((id.to_string(), p.clone(), PortSide::Input), ty.to_string());
							let mut fp = FlowPort::new(p, p, PortSide::Input, kind).with_type_label(ty);
							if let Some(col) = port_type_color(p, Some(ty), kind) {
								fp = fp.with_color(col);
							}
							fn_.inputs.push(fp);
						}
					}
					if let Some(outs) = inferred_out.get(id) {
						for p in outs {
							let kind = infer_port_kind(p);
							let ty = infer_port_type(p, kind);
							port_kinds.insert((id.to_string(), p.clone(), PortSide::Output), kind);
							port_types.insert((id.to_string(), p.clone(), PortSide::Output), ty.to_string());
							let mut fp = FlowPort::new(p, p, PortSide::Output, kind).with_type_label(ty);
							if let Some(col) = port_type_color(p, Some(ty), kind) {
								fp = fp.with_color(col);
							}
							fn_.outputs.push(fp);
						}
					}
				}
				node_indices.insert(id.to_string(), nodes.len());
				nodes.push(fn_);
			}
		}

		if let Some(aot) = self.doc.get("instances").and_then(Item::as_array_of_tables) {
			for tbl in aot.iter() {
				let Some(id) = tbl.get("id").and_then(Item::as_str) else { continue };
				let graph = tbl.get("graph").and_then(Item::as_str).unwrap_or("module");
				let pos = read_pos(tbl);
				let mut fn_ = FlowNode::new(id, format!("{id} · {graph}"), "graph.instance", pos.unwrap_or([0.0, 0.0]));
				fn_.kind = NodeKind::ModuleInstance;
				fn_.header_color = Some(0x7c5dfa);
				fn_.can_open_graph = true;
				fn_.deletable = false;
				fn_.chips.push(("module".into(), 0x7c5dfa));
				if let Some(root) = profile_root {
					let mod_path = root.join(format!("{graph}.flowgraph.toml"));
					if let Ok(raw) = std::fs::read_to_string(&mod_path) {
						if let Ok(mdoc) = raw.parse::<DocumentMut>() {
							for (side_key, side) in [("inputs", PortSide::Input), ("outputs", PortSide::Output)] {
								if let Some(plist) = mdoc
									.get("graph")
									.and_then(Item::as_table_like)
									.and_then(|g| g.get(side_key))
									.and_then(Item::as_array_of_tables)
								{
									for pt in plist.iter() {
										let Some(pname) = pt.get("name").and_then(Item::as_str) else { continue };
										let pty = pt.get("type").and_then(Item::as_str).unwrap_or("string");
										let kind = port_kind_from_str(pty, pty == "exec");
										port_kinds.insert((id.to_string(), pname.to_string(), side), kind);
										let mut fp = FlowPort::new(pname, pname, side, kind);
										if let Some(col) = port_type_color(pname, Some(pty), kind) {
											fp = fp.with_color(col);
										}
										if side == PortSide::Input {
											fn_.inputs.push(fp);
										} else {
											fn_.outputs.push(fp);
										}
									}
								}
							}
						}
					}
				}
				node_indices.insert(id.to_string(), nodes.len());
				nodes.push(fn_);
			}
		}

		let groups: Vec<FlowGroup> = self
			.doc
			.get("groups")
			.and_then(Item::as_array_of_tables)
			.into_iter()
			.flat_map(|aot| aot.iter())
			.filter_map(|t| {
				let id = t.get("id")?.as_str()?.to_string();
				let label = t.get("label").and_then(Item::as_str).unwrap_or(&id).to_string();
				let node_ids = t
					.get("node_ids")
					.and_then(Item::as_array)
					.map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
					.unwrap_or_default();
				let color = t.get("color").and_then(Item::as_str).and_then(parse_hex_color);
				Some(FlowGroup { id, label, node_ids, color })
			})
			.collect();

		let mut edges = Vec::new();
		let mut outside = Outside { here: &self.fq, flows: &overlay.flows, catalog, names };
		for (i, (from, to, is_portal)) in raw_edges.iter().enumerate() {
			let (Some((fn_id, fp)), Some((tn_id, tp))) = (end_of(from), end_of(to)) else {
				continue;
			};
			for (id, port, side) in [(&fn_id, &fp, PortSide::Output), (&tn_id, &tp, PortSide::Input)] {
				outside.reach(id, port, side, &mut nodes, &mut node_indices);
			}
			if !node_indices.contains_key(&fn_id) || !node_indices.contains_key(&tn_id) {
				continue;
			}
			let kind = port_kinds
				.get(&(fn_id.clone(), fp.clone(), PortSide::Output))
				.copied()
				.unwrap_or_else(|| infer_port_kind(&fp));
			let from_ty = port_types.get(&(fn_id.clone(), fp.clone(), PortSide::Output)).map(String::as_str);
			let to_ty = port_types.get(&(tn_id.clone(), tp.clone(), PortSide::Input)).map(String::as_str);
			let type_mismatch = match (from_ty, to_ty) {
				(Some(a), Some(b)) => !socket_type_compatible(a, b),
				_ => false,
			};
			let is_live = overlay.node_pulses.get(&fn_id).is_some_and(|&v| v > 0.25)
				&& overlay.node_pulses.get(&tn_id).is_some_and(|&v| v > 0.15);
			let style = if *is_portal {
				EdgeStyle::Portal
			} else if type_mismatch {
				EdgeStyle::TypeMismatch
			} else if is_live {
				EdgeStyle::Live
			} else if kind == PortKind::Exec {
				EdgeStyle::Exec
			} else {
				EdgeStyle::Data
			};
			edges.push(FlowEdge {
				id: format!("e-{i}"),
				from_node: fn_id,
				from_port: fp,
				to_node: tn_id,
				to_port: tp,
				style,
				animated: style == EdgeStyle::Exec || style == EdgeStyle::Live,
				label: None,
			});
		}

		// ほかの配線の側に書かれた、ここへ来る線とここから出る線。
		for (i, (from, to)) in overlay.flows.iter().filter(|(fq, _)| **fq != self.fq).flat_map(|(_, f)| &f.leaving).enumerate() {
			let home = |end: &End| end.0.rsplit_once("::").is_some_and(|(at, _)| at == self.fq);
			if !home(from) && !home(to) {
				continue;
			}
			let [a, b] = [(from, PortSide::Output), (to, PortSide::Input)].map(|(end, side)| {
				let id = if home(end) { end.0[self.fq.len() + 2..].to_string() } else { end.0.clone() };
				outside.reach(&id, &end.1, side, &mut nodes, &mut node_indices);
				(id, end.1.clone())
			});
			if node_indices.contains_key(&a.0) && node_indices.contains_key(&b.0) {
				edges.push(FlowEdge {
					id: format!("{ELSEWHERE}{i}"),
					from_node: a.0,
					from_port: a.1,
					to_node: b.0,
					to_port: b.1,
					style: EdgeStyle::Portal,
					animated: false,
					label: None,
				});
			}
		}

		place_outside(&mut nodes, &edges);
		FlowScene { nodes, edges, groups }
	}
}

/// ほかの配線の側に書かれた線の印。ここからは消せない。
pub const ELSEWHERE: &str = "x-";

/// ほかの配線にある相手を、図へ足す係。
struct Outside<'a> {
	here: &'a str,
	flows: &'a FlowMap,
	catalog: &'a Catalog,
	names: &'a SceneNames,
}

impl Outside<'_> {
	/// 線の端がほかの配線にあれば、その相手と口を図に置く。手元のノードなら、足りない口だけを足す。
	fn reach(&mut self, id: &str, port: &str, side: PortSide, nodes: &mut Vec<FlowNode>, at: &mut HashMap<String, usize>) {
		let away = id.rsplit_once("::");
		if !at.contains_key(id) {
			let Some((path, node)) = away else { return };
			let known: HashSet<String> = self.flows.keys().cloned().collect();
			let flow = self.flows.get(&resolve_flow(path, self.here, &known));
			let feature = flow.and_then(|f| f.nodes.get(node));
			let title = feature.map(|f| self.catalog.get(f).map_or_else(|| humanize_feature(f), |c| c.title.clone()));
			let mut there = FlowNode::new(id, title.unwrap_or_else(|| node.to_string()), "", [0.0, 0.0]);
			there.kind = NodeKind::Portal;
			(there.draggable, there.deletable) = (false, false);
			if let Some(flow) = flow {
				there.can_open_graph = true;
				there.chips.push((flow.title.clone(), 0x7c5dfa));
			}
			if feature.is_none() {
				there.warning = Some(self.names.gone.clone());
			}
			at.insert(id.to_string(), nodes.len());
			nodes.push(there);
		}
		let entry = away.and_then(|(path, node)| {
			let known: HashSet<String> = self.flows.keys().cloned().collect();
			self.catalog.get(self.flows.get(&resolve_flow(path, self.here, &known))?.nodes.get(node)?)
		});
		let there = &mut nodes[at[id]];
		let (ports, listed) = match side {
			PortSide::Input => (&mut there.inputs, entry.map(|e| &e.inputs)),
			PortSide::Output => (&mut there.outputs, entry.map(|e| &e.outputs)),
		};
		if ports.iter().any(|p| p.name == port) {
			return;
		}
		let spec = listed.and_then(|l| l.iter().find(|p| p.name == port));
		let kind = spec.map_or_else(|| infer_port_kind(port), |p| port_kind_from_str(&p.ty, p.is_exec));
		let ty = spec.map_or(infer_port_type(port, kind), |p| &p.ty);
		let mut new = FlowPort::new(port, spec.map_or_else(|| port.to_string(), |p| self.names.port(p)), side, kind).with_type_label(ty);
		if let Some(color) = port_type_color(port, Some(ty), kind) {
			new = new.with_color(color);
		}
		ports.push(new);
	}
}

/// 外の相手は場所を持たない。つながる手元のノードの、線の向きの側へ、重ならないように並べる。
pub fn place_outside(nodes: &mut [FlowNode], edges: &[FlowEdge]) {
	let mut taken: Vec<[f32; 4]> = nodes.iter().filter(|n| n.kind != NodeKind::Portal).map(room_of).collect();
	let near: HashMap<String, [f32; 4]> = nodes.iter().map(|n| (n.id.clone(), room_of(n))).collect();
	for node in nodes.iter_mut().filter(|n| n.kind == NodeKind::Portal) {
		let size = estimate_node_size(node);
		let next = edges.iter().find_map(|e| {
			let (other, side) = if e.to_node == node.id { (&e.from_node, 1.0) } else if e.from_node == node.id { (&e.to_node, -1.0) } else { return None };
			Some((near.get(other)?, side))
		});
		if let Some((at, side)) = next {
			node.pos = [if side > 0.0 { at[2] + 90.0 } else { at[0] - 90.0 - size[0] }, at[1]];
		}
		while let Some(hit) = taken.iter().find(|t| {
			let r = room_of(node);
			r[0] < t[2] + 20.0 && t[0] < r[2] + 20.0 && r[1] < t[3] + 20.0 && t[1] < r[3] + 20.0
		}) {
			node.pos[1] = hit[3] + 24.0;
		}
		taken.push(room_of(node));
	}
}

/// ノードの左、上、右、下。
fn room_of(node: &FlowNode) -> [f32; 4] {
	let size = estimate_node_size(node);
	[node.pos[0], node.pos[1], node.pos[0] + size[0], node.pos[1] + size[1]]
}

/// Exact Flowgraph static type compatibility matching `src/flowgraph/socket.rs`.
pub fn socket_type_compatible(from_raw: &str, to_raw: &str) -> bool {
	let a = from_raw.trim().to_ascii_lowercase();
	let b = to_raw.trim().to_ascii_lowercase();
	if a.is_empty() || b.is_empty() || a == "any" || b == "any" || a == b {
		return true;
	}
	if a == "exec" || b == "exec" {
		return a == "exec" && b == "exec";
	}
	if matches!((a.as_str(), b.as_str()), ("float", "quantity") | ("quantity", "float")) {
		return true;
	}
	if a == "quantity" && b == "string" {
		return true;
	}
	if matches!((a.as_str(), b.as_str()), ("string", "datetime") | ("datetime", "string")) {
		return true;
	}
	if matches!((a.as_str(), b.as_str()), ("json", "motion_frame") | ("motion_frame", "json") | ("json", "unmf") | ("unmf", "json")) {
		return true;
	}
	if (a == "json" && b.starts_with("record<")) || (b == "json" && a.starts_with("record<")) {
		return true;
	}
	for prefix in ["list<", "map<", "option<", "result<"] {
		if a.starts_with(prefix) && a.ends_with('>') && b.starts_with(prefix) && b.ends_with('>') {
			let ia = &a[prefix.len()..a.len() - 1];
			let ib = &b[prefix.len()..b.len() - 1];
			return socket_type_compatible(ia, ib);
		}
	}
	false
}

pub fn can_connect(scene: &FlowScene, fn_id: &str, fp: &str, tn_id: &str, tp: &str) -> ConnectCheck {
	if fn_id == tn_id {
		return ConnectCheck::deny("self loop");
	}
	if scene
		.edges
		.iter()
		.any(|e| e.from_node == fn_id && e.from_port == fp && e.to_node == tn_id && e.to_port == tp)
	{
		return ConnectCheck::deny("duplicate edge");
	}
	let from_ty = scene
		.node(fn_id)
		.and_then(|n| n.outputs.iter().find(|p| p.name == fp))
		.and_then(|p| p.type_label.as_deref());
	let to_ty = scene
		.node(tn_id)
		.and_then(|n| n.inputs.iter().find(|p| p.name == tp))
		.and_then(|p| p.type_label.as_deref());
	if let (Some(a), Some(b)) = (from_ty, to_ty) {
		if !socket_type_compatible(a, b) {
			return ConnectCheck::deny(format!("type mismatch: {a} -> {b}"));
		}
	}
	ConnectCheck::allow()
}

pub fn active_profile_info() -> (String, Option<PathBuf>) {
	let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
		return ("default".into(), None);
	};
	let base = appdata.join("UN Virtual Avatar Connect");
	let settings_path = base.join("settings.toml");
	let profile_id = std::fs::read_to_string(&settings_path)
		.ok()
		.and_then(|s| toml::from_str::<toml::Value>(&s).ok())
		.and_then(|v| v.get("activeProfileId").and_then(toml::Value::as_str).map(str::to_string))
		.unwrap_or_else(|| "un-virtual-avatar-connect".into());
	let dir = base.join("profiles").join(&profile_id);
	(profile_id, dir.is_dir().then_some(dir))
}

/// プロファイルの配線の置き場所。本体と同じく `conf.toml` の指定に従う。
pub fn flow_dir_of(profile: &Path) -> PathBuf {
	let named = std::fs::read_to_string(profile.join("conf.toml"))
		.ok()
		.and_then(|raw| raw.parse::<toml::Table>().ok())
		.and_then(|conf| conf.get("flowgraph_dir").and_then(toml::Value::as_str).map(str::to_string));
	profile.join(named.as_deref().unwrap_or("flowgraph"))
}

/// 置き場所の指定がないプロファイルでは、本体は配線を読まない。足す前に指定を書き、書いたなら `true`。
pub fn ensure_flow_dir(profile: &Path) -> Result<bool, String> {
	let path = profile.join("conf.toml");
	let raw = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
	let mut conf = raw.parse::<DocumentMut>().map_err(|e| format!("{}: {e}", path.display()))?;
	if conf.get("flowgraph_dir").is_some() {
		return Ok(false);
	}
	conf["flowgraph_dir"] = toml_edit::value("flowgraph");
	std::fs::write(&path, conf.to_string()).map_err(|e| format!("{}: {e}", path.display()))?;
	Ok(true)
}

pub fn discover_flowgraphs() -> (Option<PathBuf>, Vec<FlowFileEntry>) {
	let (_, profile_dir) = active_profile_info();
	let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
	if let Some(pdir) = &profile_dir {
		let local = flow_dir_of(pdir);
		if local.is_dir() {
			candidates.push((local, "profile"));
		}
	}
	#[cfg(debug_assertions)]
	if candidates.is_empty() {
		let repo_example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../flowgraph.example");
		if repo_example.is_dir() {
			candidates.push((repo_example, "example"));
		}
	}
	let Some((root, label)) = candidates.into_iter().next() else {
		return (None, Vec::new());
	};
	let mut files = Vec::new();
	collect_flowgraphs(&root, &root, label, &mut files);
	files.sort_by(|a, b| a.is_module.cmp(&b.is_module).then_with(|| a.fq.cmp(&b.fq)));
	(Some(root), files)
}

fn collect_flowgraphs(root: &Path, dir: &Path, label: &'static str, out: &mut Vec<FlowFileEntry>) {
	let Ok(rd) = std::fs::read_dir(dir) else { return };
	for entry in rd.flatten() {
		let path = entry.path();
		if path.is_dir() {
			collect_flowgraphs(root, &path, label, out);
		} else if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
			if name.ends_with(".flowgraph.toml") {
				let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
				let fq = rel.strip_suffix(".flowgraph.toml").unwrap_or(&rel).to_string();
				let is_module = fq.starts_with("modules/");
				out.push(FlowFileEntry {
					fq,
					path,
					is_module,
					source_label: label.to_string(),
				});
			}
		}
	}
}

fn read_pos(tbl: &Table) -> Option<[f32; 2]> {
	let arr = tbl.get("position")?.as_array()?;
	let x = arr.get(0)?.as_float().or_else(|| arr.get(0)?.as_integer().map(|i| i as f64))?;
	let y = arr.get(1)?.as_float().or_else(|| arr.get(1)?.as_integer().map(|i| i as f64))?;
	Some([x as f32, y as f32])
}

fn set_array_table_pos(doc: &mut DocumentMut, key: &str, id: &str, pos: [f64; 2]) -> bool {
	let Some(aot) = doc.get_mut(key).and_then(Item::as_array_of_tables_mut) else {
		return false;
	};
	for tbl in aot.iter_mut() {
		if tbl.get("id").and_then(Item::as_str) == Some(id) {
			let mut arr = Array::new();
			arr.push_formatted(Value::Float(Formatted::new(pos[0].round())));
			arr.push_formatted(Value::Float(Formatted::new(pos[1].round())));
			if let Some(existing) = tbl.get_mut("position") {
				if let Some(val) = existing.as_value_mut() {
					let decor = val.decor().clone();
					*val = Value::Array(arr);
					*val.decor_mut() = decor;
				} else {
					*existing = Item::Value(Value::Array(arr));
				}
			} else {
				tbl.insert("position", Item::Value(Value::Array(arr)));
			}
			return true;
		}
	}
	false
}

fn parse_port_ref_simple(raw: &str) -> Option<(Option<String>, String, String)> {
	// UNVAC Flowgraph syntax: `[fq_path::]node_id:port` (fallback to `node_id.port` for legacy tests).
	let (fq, rest) = if let Some((a, b)) = raw.split_once("::") {
		(Some(a.to_string()), b)
	} else {
		(None, raw)
	};
	if let Some((node, port)) = rest.rsplit_once(':') {
		if node.contains('/') {
			return Some((Some(node.to_string()), String::new(), port.to_string()));
		}
		return Some((fq, node.to_string(), port.to_string()));
	}
	let (node, port) = rest.split_once('.')?;
	Some((fq, node.to_string(), port.to_string()))
}

fn short_feature(feature: &str) -> &str {
	feature.rsplit('.').next().unwrap_or(feature)
}

fn humanize_feature(feature: &str) -> String {
	let leaf = short_feature(feature);
	let parts: Vec<String> = leaf
		.split(['_', '-'])
		.filter(|s| !s.is_empty())
		.map(|s| {
			let mut ch = s.chars();
			match ch.next() {
				Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
				None => String::new(),
			}
		})
		.collect();
	if parts.is_empty() { feature.to_string() } else { parts.join(" ") }
}

fn infer_effect_class(feature: &str) -> &'static str {
	let f = feature.to_ascii_lowercase();
	if f.contains("literal") || f.contains("format") || f.contains("regex") || f.contains("branch") || f.contains("split") || f.contains("compare") || f.contains("json.get") || f.contains("string.") {
		"pure"
	} else if f.contains("buffer") || f.contains("counter") || f.contains("gate") || f.contains("cooldown") || f.contains("store") || f.contains("state") {
		"stateful"
	} else {
		"effectful"
	}
}

/// UE Blueprint-inspired semantic header tint per node category.
pub fn category_header_color(feature: &str, effect_class: &str) -> u32 {
	let f = feature.to_ascii_lowercase();
	if f.contains("ingress") || f.contains("eventsub") || f.contains("voice") || f.contains("timer") {
		0xd94b5c // Event / Ingress (Crimson)
	} else if f.contains(".flow.") || f.contains("branch") || f.contains("switch") || f.contains("gate") || f.contains("cooldown") {
		0x5c7fa8 // Flow Control (Slate-Blue)
	} else if effect_class == "pure" || f.contains("literal") || f.contains("string") || f.contains("json") || f.contains("compare") || f.contains("regex") || f.contains("format") {
		0x27a87a // Pure / Data (Emerald)
	} else if effect_class == "stateful" || f.contains("buffer") || f.contains("counter") || f.contains("store") || f.contains("state") {
		0x9b72f2 // Stateful (Amethyst)
	} else if f.contains("instance") {
		0x7c5dfa // Module Instance (Teal-Violet)
	} else {
		0x3b82f6 // Effectful / Action (Royal Blue)
	}
}

/// UE Blueprint-inspired semantic pin/wire color per data type.
pub fn port_type_color(name: &str, ty: Option<&str>, kind: PortKind) -> Option<u32> {
	if kind == PortKind::Exec {
		return None; // Crisp ivory/ink exec spine from FlowPalette
	}
	if kind == PortKind::Table {
		return Some(0xc084fc); // Violet
	}
	if let Some(t) = ty {
		let tl = t.to_ascii_lowercase();
		if tl.contains("bool") {
			return Some(0xf87171); // Red
		} else if tl.contains("int") || tl.contains("float") || tl.contains("num") || tl.contains("quantity") {
			return Some(0x34d399); // Mint-Green
		} else if tl.contains("string") || tl.contains("text") {
			return Some(0xf472b6); // Pink
		} else if tl.contains("json") || tl.contains("object") || tl.contains("any") {
			return Some(0x38bdf8); // Sky Blue
		} else if tl.contains("table") {
			return Some(0xc084fc); // Violet
		}
	}
	let n = name.to_ascii_lowercase();
	if n.contains("condition") || n.contains("enabled") || n.starts_with("is_") || n.ends_with("_ok") || n == "flag" || n == "bool" {
		Some(0xf87171) // Bool (Red)
	} else if n.contains("duration") || n.contains("ms") || n.contains("count") || n.contains("zoom") || n.contains("intensity") || n.contains("amount") || n.contains("delay") || kind == PortKind::Quantity {
		Some(0x34d399) // Number / Quantity (Mint-Green)
	} else if n.contains("table") || n.contains("rows") {
		Some(0xc084fc) // Table (Violet)
	} else if n.contains("payload") || n.contains("meta") || n.contains("intent") || n.contains("data") || n.contains("json") || n == "value" || n == "event" {
		Some(0x38bdf8) // JSON / Any (Sky Blue)
	} else if n.contains("text") || n.contains("message") || n.contains("content") || n.contains("channel") || n.contains("title") || n.contains("url") || n.contains("key") || n.contains("path") || n.contains("easing") || n.contains("policy") || n.contains("token") || n.contains("destination") {
		Some(0xf472b6) // String (Pink)
	} else {
		Some(0x8dd9cd) // Default Mint Teal
	}
}

fn infer_port_type(name: &str, kind: PortKind) -> &'static str {
	if kind == PortKind::Exec {
		return "exec";
	}
	if kind == PortKind::Table {
		return "table";
	}
	if kind == PortKind::Quantity {
		return "quantity";
	}
	let n = name.to_ascii_lowercase();
	if n.contains("condition") || n.contains("enabled") || n.starts_with("is_") || n.ends_with("_ok") || n == "flag" || n == "bool" {
		"bool"
	} else if n.contains("duration") || n.contains("ms") || n.contains("count") || n == "zoom" || n == "intensity" {
		"int"
	} else if n.contains("payload") || n.contains("meta") || n.contains("intent") || n.contains("data") || n.contains("json") || n == "value" || n == "event" {
		"json"
	} else if n.contains("text") || n.contains("message") || n.contains("content") || n.contains("channel") || n.contains("title") || n.contains("url") || n.contains("key") || n.contains("path") || n.contains("easing") || n.contains("policy") || n.contains("token") || n.contains("destination") {
		"string"
	} else {
		"any"
	}
}

/// ノードを足す画面の一行。
#[derive(Clone, Debug)]
pub struct AddItem {
	pub feature: String,
	pub title: String,
	pub note: String,
	pub group: (usize, &'static str, &'static str),
	pub color: u32,
	/// つなぎ目から足す時に、自動でつなぐ先。
	pub port: Option<String>,
}

/// 言葉に合うノードを、近い順に並べる。`pin` があれば、そこへつなげられる物だけにする。
pub fn search_nodes(catalog: &Catalog, query: &str, pin: Option<(&str, PortSide)>) -> Vec<AddItem> {
	let query = query.trim().to_lowercase();
	let words: Vec<&str> = query.split_whitespace().collect();
	let mut found: Vec<(usize, AddItem)> = Vec::new();
	for (feature, entry) in catalog {
		let port = match pin {
			None => None,
			Some((ty, side)) => {
				let (ports, fits): (_, fn(&str, &str) -> bool) = match side {
					PortSide::Output => (&entry.inputs, |from, to| socket_type_compatible(from, to)),
					PortSide::Input => (&entry.outputs, |to, from| socket_type_compatible(from, to)),
				};
				// 同じ型を先に選ぶ。
				let Some(p) = ports.iter().find(|p| p.ty == ty).or_else(|| ports.iter().find(|p| fits(ty, &p.ty))) else { continue };
				Some(p.name.clone())
			}
		};
		let group = crate::node_names::group_of(&entry.category);
		let slug = feature.rsplit('.').next().unwrap_or_default();
		let titles = [entry.title.to_lowercase(), entry.original_title.to_lowercase()];
		let rank = |word: &str| -> Option<usize> {
			if slug == word || titles.iter().any(|t| t == word) {
				Some(0)
			} else if titles.iter().any(|t| t.starts_with(word)) || slug.starts_with(word) {
				Some(1)
			} else if titles.iter().any(|t| t.split([' ', ':', '/', '(']).any(|w| w.starts_with(word))) {
				Some(2)
			} else if titles.iter().any(|t| t.contains(word) && !word.is_ascii()) || feature.split(['.', '_']).any(|w| w.starts_with(word)) {
				Some(3)
			} else if group.1.to_lowercase().contains(word) || group.2.to_lowercase().contains(word) {
				Some(4)
			} else if titles.iter().any(|t| t.contains(word)) || feature.contains(word) {
				Some(5)
			} else if entry.description.to_lowercase().contains(word) {
				Some(6)
			} else {
				None
			}
		};
		let Some(score) = words.iter().map(|w| rank(w)).sum::<Option<usize>>() else { continue };
		// 値を渡す先として、きっかけのノードを選ぶことはまずない。
		let far = pin.is_some_and(|(_, side)| side == PortSide::Output) && group.0 == 0;
		found.push((
			score + if far { 100 } else { 0 },
			AddItem {
				feature: feature.clone(),
				title: entry.title.clone(),
				note: entry.description.clone(),
				group,
				color: category_header_color(feature, &entry.effect_class),
				port,
			},
		));
	}
	// 読み替えた名前がある物は、よく使う物でもある。
	let common = |item: &AddItem| crate::node_names::node_ja(&item.feature).is_none();
	found.sort_by(|(sa, a), (sb, b)| (sa, a.group.0, common(a), &a.title, &a.feature).cmp(&(sb, b.group.0, common(b), &b.title, &b.feature)));
	found.into_iter().map(|(_, item)| item).collect()
}

/// 右の欄に出す、ノードの値の一行。
#[derive(Clone, Debug, PartialEq)]
pub struct PropRow {
	/// 値を持つノード。
	pub node: String,
	pub key: String,
	pub label: String,
	pub ty: String,
	pub note: String,
	pub choices: Vec<String>,
	/// 書かれている値、なければ既定の値。全文で、途中で切らない。
	pub text: String,
	pub is_set: bool,
}

fn json_text(value: &serde_json::Value) -> String {
	match value {
		serde_json::Value::Null => String::new(),
		serde_json::Value::String(text) => text.clone(),
		other => other.to_string(),
	}
}

fn json_to_toml(value: &serde_json::Value) -> Option<Value> {
	use serde_json::Value as Json;
	Some(match value {
		Json::Null => return None,
		Json::Bool(b) => Value::from(*b),
		Json::Number(n) => n.as_i64().map(Value::from).or_else(|| n.as_f64().map(Value::from))?,
		Json::String(text) => Value::from(text.as_str()),
		Json::Array(items) => Value::Array(items.iter().map(json_to_toml).collect::<Option<Array>>()?),
		Json::Object(map) => {
			let mut table = toml_edit::InlineTable::new();
			for (key, value) in map {
				table.insert(key, json_to_toml(value)?);
			}
			Value::InlineTable(table)
		}
	})
}

/// 書かれた文字を、値の型に合わせて読む。合わなければ `None`。黙って文字列にはしない。
fn typed_value(ty: &str, text: &str) -> Option<Value> {
	let trimmed = text.trim();
	match ty {
		"string" | "datetime" => Some(Value::from(text)),
		"int" => trimmed.parse::<i64>().ok().map(Value::from),
		"float" => trimmed.parse::<f64>().ok().filter(|v| v.is_finite()).map(Value::from),
		"bool" => trimmed.parse::<bool>().ok().map(Value::from),
		_ => {
			let read = serde_json::from_str(trimmed).ok().and_then(|v| json_to_toml(&v)).or_else(|| trimmed.parse::<Value>().ok())?;
			(!ty.starts_with("list<") || read.is_array()).then_some(read)
		}
	}
}

fn infer_port_kind(name: &str) -> PortKind {
	let n = name.to_ascii_lowercase();
	if n == "exec" || n == "exec_in" || n == "exec_out" || n.starts_with("exec_") || n == "on_event" || n == "then" || n == "true" || n == "false" || n == "trigger" || n.starts_with("on_") || n == "done" {
		PortKind::Exec
	} else if n.contains("table") || n.contains("rows") {
		PortKind::Table
	} else if n.contains("duration") || n.contains("delay") || n.contains("count") || n.contains("amount") {
		PortKind::Quantity
	} else {
		PortKind::Data
	}
}

fn port_kind_from_str(ty: &str, is_exec: bool) -> PortKind {
	if is_exec || ty == "exec" {
		PortKind::Exec
	} else if ty.eq_ignore_ascii_case("table") {
		PortKind::Table
	} else if ty.eq_ignore_ascii_case("quantity") {
		PortKind::Quantity
	} else {
		PortKind::Data
	}
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
	if s.chars().count() <= max_chars {
		s.to_string()
	} else {
		let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
		out.push('…');
		out
	}
}

fn property_preview(tbl: &dyn toml_edit::TableLike) -> Option<String> {
	for key in ["value", "persona_id", "channels", "pattern", "template"] {
		if let Some(item) = tbl.get(key) {
			let raw = item.to_string();
			let trimmed = raw.trim();
			if !trimmed.is_empty() {
				return Some(truncate_chars(&format!("= {trimmed}"), 28));
			}
		}
	}
	None
}

pub fn prettify_slug(fq: &str) -> String {
	let raw = fq.rsplit('/').next().unwrap_or(fq);
	let raw = raw.strip_suffix(".flowgraph.toml").unwrap_or(raw);
	let raw = if raw == "main" {
		let mut parts = fq.rsplit('/');
		let _ = parts.next();
		parts.next().unwrap_or(raw)
	} else {
		raw
	};
	raw.split(['-', '_'])
		.filter(|s| !s.is_empty())
		.map(|w| {
			let mut ch = w.chars();
			match ch.next() {
				Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str()),
				None => String::new(),
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

pub fn detect_profile_api_port(profile_dir: Option<&Path>) -> Option<u16> {
	let dir = profile_dir?;
	let raw = std::fs::read_to_string(dir.join("conf.toml")).ok()?;
	for line in raw.lines() {
		let trimmed = line.trim();
		if trimmed.starts_with('#') || !trimmed.starts_with("web_ui_address") {
			continue;
		}
		if let Some((_, rhs)) = trimmed.split_once('=') {
			let addr = rhs.split('#').next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
			if let Some((_, port_str)) = addr.rsplit_once(':') {
				if let Ok(port) = port_str.trim().parse::<u16>() {
					if port >= 1024 {
						return Some(port);
					}
				}
			}
		}
	}
	None
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn preserves_comments_and_decor_on_position_edit() {
		let src = "# Keep top comment\n[meta]\ndescription = \"Sample\"\nlibrary_uses = [\"core\"]\n\n[[nodes]]\nid = \"n1\"\nfeature = \"core.literal\"\nposition = [10.0, 20.0] # inline note\n\n[nodes.properties]\nvalue = \"hello\"\n";
		let mut doc = LocalFlowDoc::parse("test", PathBuf::from("test.flowgraph.toml"), src).unwrap();
		assert!(doc.commit_node_moves(&[("n1".into(), [120.0, 240.0])]));
		let out = doc.render_toml();
		assert!(out.contains("# Keep top comment"));
		assert!(out.contains("# inline note"));
		assert!(out.contains("library_uses = [\"core\"]"));
		assert!(out.contains("120") && out.contains("240"));
		assert!(doc.undo());
		assert!(!doc.is_dirty());
		assert_eq!(doc.render_toml(), src);
	}

	#[test]
	fn parses_colon_port_refs_and_projects_edges() {
		let src = "[[nodes]]\nid = \"a\"\nfeature = \"flowgraph.ingress.twitch_eventsub\"\nposition = [0, 0]\n[[nodes]]\nid = \"b\"\nfeature = \"flowgraph.flow.branch\"\nposition = [320, 0]\n[[edges]]\nfrom = \"a:exec_out\"\nto = \"b:exec_in\"\n";
		let doc = LocalFlowDoc::parse("test", PathBuf::from("test.flowgraph.toml"), src).unwrap();
		let scene = doc.to_scene(None, &bundled_catalog());
		assert_eq!(scene.nodes.len(), 2);
		assert_eq!(scene.edges.len(), 1);
		assert!(scene.nodes[0].outputs.len() >= 5);
		assert!(scene.nodes.iter().flat_map(|n| n.inputs.iter().chain(&n.outputs)).all(|p| !p.name.starts_with("__")));
		assert_eq!(scene.nodes[1].inputs.iter().find(|p| p.name == "exec_in").unwrap().type_label.as_deref(), Some("exec"));
		assert_eq!(scene.nodes[0].outputs[0].kind, PortKind::Exec);
		assert!(scene.nodes[1].inputs.iter().any(|p| p.name == "exec_in"));
		assert_eq!(scene.edges[0].style, EdgeStyle::Exec);
	}

	const CHAT: &str = include_str!("../../../flowgraph.example/chat-echo/main.flowgraph.toml");
	const TTS: &str = include_str!("../../../flowgraph.example/chat-echo/tts.flowgraph.toml");

	fn scene_with_others(fq: &str, raw: &str) -> FlowScene {
		let flows = [("chat-echo/main", "Chat", CHAT), ("chat-echo/tts", "Voice", TTS)].map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()));
		let overlay = SceneOverlay { flows: sketch(&flows).into(), ..SceneOverlay::default() };
		LocalFlowDoc::parse(fq, PathBuf::new(), raw).unwrap().to_scene_with_overlay(None, &bundled_catalog(), &overlay)
	}

	#[test]
	fn wires_to_another_wiring_show_what_they_reach_from_both_sides() {
		let scene = scene_with_others("chat-echo/main", CHAT);
		let there = scene.node("./tts::speaker").expect("the other end is drawn");
		assert_eq!((there.kind, there.can_open_graph, there.deletable), (NodeKind::Portal, true, false));
		assert_eq!((there.chips[0].0.as_str(), there.inputs.len(), &there.warning), ("Voice", 2, &None));
		assert!(there.pos[0] > scene.node("in").unwrap().pos[0]);
		assert_eq!(scene.edges.iter().filter(|e| e.style == EdgeStyle::Portal).count(), 2);

		// 相手の側からも、来る線が見える。
		let scene = scene_with_others("chat-echo/tts", TTS);
		let from = scene.node("chat-echo/main::in").expect("where the text comes from");
		assert!(from.pos[0] < scene.node("speaker").unwrap().pos[0]);
		assert_eq!(scene.edges.iter().filter(|e| e.id.starts_with(ELSEWHERE)).count(), 2);

		let lost = scene_with_others("chat-echo/main", &CHAT.replace("./tts::speaker", "./tts::nobody"));
		assert!(lost.node("./tts::nobody").unwrap().warning.is_some());
	}

	#[test]
	fn a_node_is_not_mistaken_for_one_with_the_same_name_elsewhere() {
		let raw = format!("{CHAT}\n[[nodes]]\nid = \"speaker\"\nfeature = \"flowgraph.tts.speak\"\nposition = [0, 0]\n");
		let scene = scene_with_others("chat-echo/main", &raw);
		assert!(scene.edges.iter().all(|e| e.to_node == "./tts::speaker"));
		let mut doc = LocalFlowDoc::parse("chat-echo/main", PathBuf::new(), &raw).unwrap();
		assert!(doc.delete_items(&["speaker".into()], &[]));
		assert_eq!(doc.edge_count(), 2);
	}

	#[test]
	fn other_wirings_are_found_the_way_the_engine_finds_them() {
		let known = ["a/main", "a/b", "c"].map(str::to_string).into();
		for (path, here, found) in [("./b", "a/main", "a/b"), ("../c", "a/b", "c"), ("a", "c", "a/main"), ("/a/b", "c", "a/b"), ("a/b", "a/main", "a/b")] {
			assert_eq!(resolve_flow(path, here, &known), found, "{path} from {here}");
		}
	}

	#[test]
	fn a_draft_touches_no_file_until_it_is_saved_and_never_replaces_one() {
		let dir = tempfile::tempdir().unwrap();
		let (fq, path) = free_name(dir.path(), "chat-echo/main");
		assert_eq!(fq, "chat-echo/main-2");
		let mut blank = LocalFlowDoc::draft("x".into(), path.clone(), "新しい \"配線\"", None).unwrap();
		assert!(!blank.is_dirty() && blank.is_draft());
		assert!(blank.add_node("say", "flowgraph.tts.speak", [0.0, 0.0]).is_some() && blank.is_dirty());

		let mut copy = LocalFlowDoc::draft(fq, path.clone(), "写し", Some(CHAT)).unwrap();
		assert!(copy.is_dirty() && !copy.can_undo() && !path.exists());
		assert_eq!((copy.title(), copy.edge_count()), ("写し", 2));
		assert!(copy.save_offline(false).unwrap());
		assert!(!copy.is_draft() && !copy.is_dirty());
		let saved = std::fs::read_to_string(&path).unwrap();
		assert!(saved.contains("# VAC Flowgraph example") && saved.contains("title = \"写し\""));

		assert!(blank.save_offline(true).is_err(), "someone else took the name");
		assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
	}

	#[test]
	fn add_node_preserves_comments_and_undoes() {
		let src = "# header comment\n[[nodes]]\nid = \"branch\"\nfeature = \"flowgraph.flow.branch\"\nposition = [0, 0]\n";
		let mut doc = LocalFlowDoc::parse("test", PathBuf::from("test.flowgraph.toml"), src).unwrap();
		let inserted = doc.add_node("branch", "flowgraph.flow.branch", [220.0, 140.0]).unwrap();
		assert_eq!(inserted, "branch_2");
		assert!(doc.is_dirty());
		assert_eq!(doc.node_count(), 2);
		assert!(doc.render_toml().contains("# header comment"));
		assert!(doc.undo());
		assert!(!doc.is_dirty());
		assert_eq!(doc.render_toml(), src);
	}

	#[test]
	fn spec_type_compatibility_and_lossless_edits() {
		assert!(socket_type_compatible("exec", "exec"));
		assert!(!socket_type_compatible("exec", "string"));
		assert!(socket_type_compatible("float", "quantity"));
		assert!(socket_type_compatible("quantity", "string"));
		assert!(socket_type_compatible("json", "motion_frame") && socket_type_compatible("motion_frame", "json"));
		assert!(!socket_type_compatible("string", "motion_frame"));
		assert!(socket_type_compatible("json", "record<alert>"));
		assert!(!socket_type_compatible("string", "int"));

		let src = "# top\n[[nodes]]\nid = \"a\"\nfeature = \"flowgraph.literal.string\"\nposition = [0, 0]\n[nodes.properties]\nvalue = \"hi\" # inline\n[[nodes]]\nid = \"b\"\nfeature = \"flowgraph.debug.log\"\nposition = [300, 0]\n[[edges]]\nfrom = \"a:value\"\nto = \"b:value\"\n";
		let mut doc = LocalFlowDoc::parse("test", PathBuf::from("test.flowgraph.toml"), src).unwrap();
		assert!(doc.set_node_property("a", "value", "string", "updated").unwrap());
		assert!(doc.render_toml().contains("# inline"));
		assert!(doc.render_toml().contains("\"updated\""));
		let gid = doc.add_group("My Group", &["a".into(), "b".into()], "#8dd9cd").unwrap();
		assert_eq!(gid, "group_1");
		assert_eq!(doc.group_count(), 1);
		assert!(doc.disconnect_port("a", "value", PortSide::Output));
		assert_eq!(doc.edge_count(), 0);
		assert!(doc.undo() && doc.undo() && doc.undo());
		assert!(!doc.is_dirty());
		assert_eq!(doc.render_toml(), src);
	}

	/// 本体の登録にないノードを足すと、配線全体が読み込まれなくなる。
	#[test]
	fn only_nodes_the_engine_has_are_offered_and_the_closest_comes_first() {
		let mut catalog = bundled_catalog();
		assert!(catalog.len() > 300);
		for gone in ["debug.log", "ingress.timer", "flow.switch", "regex.match", "state.counter", "avatar.intent_play"] {
			assert!(!catalog.contains_key(&format!("flowgraph.{gone}")), "{gone}");
		}
		let first = |catalog: &Catalog, q: &str| search_nodes(catalog, q, None).first().map(|i| i.feature.clone()).unwrap_or_default();
		assert_eq!(first(&catalog, "log"), "flowgraph.util.log");
		localize_catalog(&mut catalog, true);
		assert_eq!(first(&catalog, "delay"), "flowgraph.util.delay");
		assert_eq!(first(&catalog, "読み上げ"), "flowgraph.tts.speak");
		assert_eq!(first(&catalog, "字幕"), "flowgraph.bos.output");
		assert_eq!(first(&catalog, "少し待つ"), "flowgraph.util.delay");
		assert!(search_nodes(&catalog, "ありえない言葉", None).is_empty());
		// 読み替えた名前は、実在するノードにだけ付ける。
		for item in search_nodes(&catalog, "", Some(("string", PortSide::Output))) {
			let port = item.port.unwrap();
			let ty = &catalog[&item.feature].inputs.iter().find(|p| p.name == port).unwrap().ty;
			assert!(socket_type_compatible("string", ty), "{}", item.feature);
		}
	}

	/// 本体が受け付ける同梱の配線を、窓が誤りと言わない。
	#[test]
	fn shipped_wiring_has_no_false_alarms() {
		let catalog = bundled_catalog();
		let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
		let mut files = Vec::new();
		for dir in ["flowgraph.example", "profile.template", "apps/un-connect/recipes"] {
			collect_flowgraphs(&root.join(dir), &root.join(dir), "example", &mut files);
		}
		assert!(files.len() > 10, "{}", files.len());
		let read = |f: &FlowFileEntry| (f.fq.clone(), f.fq.clone(), std::fs::read_to_string(&f.path).unwrap());
		let overlay = SceneOverlay { flows: sketch(&files.iter().map(read).collect::<Vec<_>>()).into(), ..SceneOverlay::default() };
		let mut wrong = Vec::new();
		for file in &files {
			let doc = LocalFlowDoc::load(&file.fq, &file.path).unwrap();
			let scene = doc.to_scene_with_overlay(None, &catalog, &overlay);
			wrong.extend(scene.nodes.iter().filter(|n| n.warning.is_some()).map(|n| format!("{}::{}", file.fq, n.id)));
			let bad = scene.edges.iter().filter(|e| e.style == EdgeStyle::TypeMismatch);
			wrong.extend(bad.map(|e| format!("{}: {}:{} -> {}:{}", file.fq, e.from_node, e.from_port, e.to_node, e.to_port)));
		}
		assert!(wrong.is_empty(), "{wrong:#?}");
	}

	#[test]
	fn values_are_never_cut_or_turned_into_text_by_mistake() {
		let long = "あ".repeat(300);
		let src = format!("[[nodes]]\nid = \"a\"\nfeature = \"flowgraph.literal.string\"\n[nodes.properties]\nvalue = \"{long}\"\n\n[[nodes]]\nid = \"n\"\nfeature = \"flowgraph.literal.int\"\n\n[[nodes]]\nid = \"j\"\nfeature = \"flowgraph.literal.json\"\n");
		let catalog = bundled_catalog();
		let mut doc = LocalFlowDoc::parse("t", PathBuf::from("t.flowgraph.toml"), &src).unwrap();
		assert_eq!(doc.prop_rows("a", &catalog)[0].text, long);
		// 足したばかりのノードにも、値の欄がある。
		let row = &doc.prop_rows("n", &catalog)[0];
		assert_eq!((row.key.as_str(), row.is_set), ("value", false));
		assert!(doc.set_node_property("n", "value", "int", "12個").is_err());
		assert!(!doc.is_dirty());
		assert!(doc.set_node_property("n", "value", "int", "12").unwrap());
		assert!(doc.set_node_property("j", "value", "json", r#"{"a": [1, true, "x"]}"#).unwrap());
		let saved: toml::Value = toml::from_str(&doc.render_toml()).unwrap();
		assert_eq!(saved["nodes"][1]["properties"]["value"].as_integer(), Some(12));
		assert_eq!(saved["nodes"][2]["properties"]["value"]["a"][2].as_str(), Some("x"));
	}

	#[test]
	fn one_wire_replaces_another_only_where_one_fits() {
		let mut doc = LocalFlowDoc::parse("t", PathBuf::from("t.flowgraph.toml"), "[[edges]]\nfrom = \"a:value\"\nto = \"c:text\"\n").unwrap();
		assert!(doc.add_edge("b", "value", "c", "text", true));
		assert_eq!(doc.edge_count(), 1);
		assert!(doc.add_edge("d", "value", "c", "text", false));
		assert_eq!(doc.edge_count(), 2);
		assert!(doc.undo() && doc.undo());
		assert!(doc.render_toml().contains("a:value"));
	}

	#[test]
	fn saving_never_overwrites_a_change_made_elsewhere() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("t.flowgraph.toml");
		std::fs::write(&path, "# 元\n").unwrap();
		let mut doc = LocalFlowDoc::load("t", &path).unwrap();
		doc.add_node("log", "flowgraph.util.log", [0.0, 0.0]);
		std::fs::write(&path, "# ほかで変えた\n").unwrap();
		assert_eq!(doc.save_offline(false), Ok(false));
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "# ほかで変えた\n");
		assert!(doc.is_dirty());
		assert_eq!(doc.save_offline(true), Ok(true));
		assert!(!doc.is_dirty() && std::fs::read_to_string(&path).unwrap().contains("util.log"));
		assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
		// 保存を待つ間に進めた編集は、未保存のまま残る。
		doc.add_node("a", "flowgraph.util.log", [0.0, 0.0]);
		let sent = doc.render_toml();
		doc.add_node("b", "flowgraph.util.log", [0.0, 0.0]);
		doc.mark_saved(sent);
		assert!(doc.is_dirty());
	}

	#[test]
	fn problems_name_the_wiring_and_the_node() {
		let json = serde_json::json!({"root_dir": "//?/C:/p/flowgraph", "diagnostics": [
			{"severity": "error", "message": "未登録", "file": r"\\?\C:\p\flowgraph\features\x\main.flowgraph.toml", "node": "log"},
			{"severity": "warning", "message": "気にしない"},
			{"severity": "error", "message": "接点", "node": "a/main::n"}]});
		let found: Vec<_> = parse_problems(&json).into_iter().map(|p| (p.fq, p.node)).collect();
		assert_eq!(found, [("features/x/main".to_string(), "log".to_string()), ("a/main".into(), "n".into())]);
	}

	#[test]
	fn detects_profile_api_port_from_conf_toml() {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(
			dir.path().join("conf.toml"),
			"# web_ui_address = \"127.0.0.1:40000\"\nweb_ui_address = \"127.0.0.1:57123\"\n",
		)
		.unwrap();
		assert_eq!(detect_profile_api_port(Some(dir.path())), Some(57123));
		assert_eq!(detect_profile_api_port(None), None);
	}
}
