//! Lossless `toml_edit`-backed editor document for `*.flowgraph.toml`.
//!
//! Unlike the legacy JS `serializeFlowgraph()` which rebuilt TOML from scratch
//! (dropping comments and risking field omissions like `[meta].library_uses`),
//! `FlowgraphDocument` keeps the original `toml_edit::DocumentMut` alongside the
//! typed `FlowgraphFile` AST and applies surgical edits to both. Every save
//! re-validates through `parse_flowgraph_file` before bytes touch disk.

use crate::flowgraph::loader::file::{
	EdgeEntry, FlowgraphFile, FlowgraphGroupDef, NodeEntry, parse_flowgraph_file,
};
use crate::flowgraph::loader::reference::parse_port_ref;
use crate::flowgraph::loader::{Diagnostic, DiagnosticCode, LoadError};
use std::collections::BTreeSet;
use std::path::Path;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Formatted, InlineTable, Item, Table, Value};

#[derive(Clone, Debug)]
pub struct FlowgraphDocument {
	pub parsed: FlowgraphFile,
	doc: DocumentMut,
	original_toml: String,
	dirty: bool,
	prefer_crlf: bool,
}

impl FlowgraphDocument {
	/// Parse raw `.flowgraph.toml` into both typed AST and format-preserving `toml_edit::DocumentMut`.
	pub fn parse(raw: &str, file_hint: Option<&Path>) -> Result<Self, LoadError> {
		let parsed = parse_flowgraph_file(raw, file_hint)?;
		let doc = raw.parse::<DocumentMut>().map_err(|e| {
			let mut d = Diagnostic::error(DiagnosticCode::TomlParse, format!("toml_edit パース失敗: {e}"));
			if let Some(p) = file_hint {
				d = d.with_file(p.to_path_buf());
			}
			LoadError::from_single(d)
		})?;
		let crlf_count = raw.matches("\r\n").count();
		let lf_only_count = raw.matches('\n').count().saturating_sub(crlf_count);
		let prefer_crlf = crlf_count > 0 && lf_only_count == 0;
		Ok(Self {
			parsed,
			doc,
			original_toml: raw.to_string(),
			dirty: false,
			prefer_crlf,
		})
	}

	pub fn original_toml(&self) -> &str {
		&self.original_toml
	}

	pub fn is_dirty(&self) -> bool {
		self.dirty
	}

	/// Export the edited document and re-verify it parses cleanly through `parse_flowgraph_file`.
	pub fn to_toml_validated(&self) -> Result<String, LoadError> {
		let out = if !self.dirty {
			self.original_toml.clone()
		} else {
			let rendered = self.doc.to_string();
			if self.prefer_crlf {
				rendered.replace("\r\n", "\n").replace('\n', "\r\n")
			} else {
				rendered
			}
		};
		parse_flowgraph_file(&out, None)?;
		Ok(out)
	}

	/// Raw serialized `toml_edit` output (ignoring `dirty`) for structural roundtrip tests.
	#[cfg(test)]
	pub(crate) fn render_doc_lf(&self) -> String {
		self.doc.to_string().replace("\r\n", "\n")
	}

	pub fn set_node_position(&mut self, id: &str, pos: [f64; 2]) -> bool {
		let Some(idx) = self.parsed.nodes.iter().position(|n| n.id == id) else {
			return false;
		};
		self.parsed.nodes[idx].position = Some(pos);
		if let Some(tbl) = find_table_by_id_mut(&mut self.doc, "nodes", id) {
			if let Some(existing) = tbl.get_mut("position") {
				replace_item_value_preserving_decor(existing, position_array(pos));
			} else {
				tbl.insert("position", Item::Value(position_array(pos)));
			}
			self.dirty = true;
			return true;
		}
		false
	}

	pub fn set_instance_position(&mut self, id: &str, pos: [f64; 2]) -> bool {
		let Some(idx) = self.parsed.instances.iter().position(|i| i.id == id) else {
			return false;
		};
		self.parsed.instances[idx].position = Some(pos);
		if let Some(tbl) = find_table_by_id_mut(&mut self.doc, "instances", id) {
			if let Some(existing) = tbl.get_mut("position") {
				replace_item_value_preserving_decor(existing, position_array(pos));
			} else {
				tbl.insert("position", Item::Value(position_array(pos)));
			}
			self.dirty = true;
			return true;
		}
		false
	}

	pub fn add_node(&mut self, entry: NodeEntry) -> Result<(), String> {
		if self.parsed.nodes.iter().any(|n| n.id == entry.id) {
			return Err(format!("node id already exists: {}", entry.id));
		}
		let mut tbl = Table::new();
		tbl.insert("id", Item::Value(Value::from(entry.id.as_str())));
		tbl.insert("feature", Item::Value(Value::from(entry.feature.as_str())));
		if let Some(pos) = entry.position {
			tbl.insert("position", Item::Value(position_array(pos)));
		}
		if !entry.properties.is_empty() {
			let mut props = Table::new();
			for (k, v) in &entry.properties {
				props.insert(k, Item::Value(to_toml_edit_value(v)));
			}
			tbl.insert("properties", Item::Table(props));
		}
		ensure_array_of_tables(&mut self.doc, "nodes").push(tbl);
		self.parsed.nodes.push(entry);
		self.dirty = true;
		Ok(())
	}

	/// Remove nodes by ID, also removing incident edges and pruning empty `[[groups]]`.
	pub fn remove_nodes(&mut self, ids: &[String]) -> usize {
		if ids.is_empty() {
			return 0;
		}
		let drop_set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
		let before = self.parsed.nodes.len();
		self.parsed.nodes.retain(|n| !drop_set.contains(n.id.as_str()));
		let removed = before - self.parsed.nodes.len();
		if removed == 0 {
			return 0;
		}

		// Remove from [[nodes]]
		if let Some(arr) = self.doc.get_mut("nodes").and_then(Item::as_array_of_tables_mut) {
			arr.retain(|t| t.get("id").and_then(Item::as_str).is_none_or(|id| !drop_set.contains(id)));
		}

		// Remove incident edges
		self.parsed.edges.retain(|e| {
			let f = parse_port_ref(&e.from).ok().map(|r| r.node_id);
			let t = parse_port_ref(&e.to).ok().map(|r| r.node_id);
			!f.is_some_and(|n| drop_set.contains(n.as_str())) && !t.is_some_and(|n| drop_set.contains(n.as_str()))
		});
		if let Some(arr) = self.doc.get_mut("edges").and_then(Item::as_array_of_tables_mut) {
			arr.retain(|t| {
				let from = t.get("from").and_then(Item::as_str).unwrap_or("");
				let to = t.get("to").and_then(Item::as_str).unwrap_or("");
				let f = parse_port_ref(from).ok().map(|r| r.node_id);
				let tr = parse_port_ref(to).ok().map(|r| r.node_id);
				!f.is_some_and(|n| drop_set.contains(n.as_str())) && !tr.is_some_and(|n| drop_set.contains(n.as_str()))
			});
		}

		// Prune node_ids in [[groups]]
		self.parsed.groups.retain_mut(|g| {
			g.node_ids.retain(|id| !drop_set.contains(id.as_str()));
			!g.node_ids.is_empty()
		});
		if let Some(arr) = self.doc.get_mut("groups").and_then(Item::as_array_of_tables_mut) {
			let mut keep = Vec::new();
			for i in 0..arr.len() {
				if let Some(t) = arr.get_mut(i) {
					if let Some(nids) = t.get_mut("node_ids").and_then(Item::as_array_mut) {
						nids.retain(|v| v.as_str().is_none_or(|id| !drop_set.contains(id)));
						keep.push(!nids.is_empty());
					} else {
						keep.push(true);
					}
				}
			}
			let mut idx = 0usize;
			arr.retain(|_| {
				let k = keep.get(idx).copied().unwrap_or(true);
				idx += 1;
				k
			});
		}
		self.dirty = true;

		removed
	}

	pub fn add_edge(&mut self, from: &str, to: &str) -> bool {
		if self.parsed.edges.iter().any(|e| e.from == from && e.to == to) {
			return false;
		}
		self.parsed.edges.push(EdgeEntry {
			from: from.to_string(),
			to: to.to_string(),
		});
		let mut tbl = Table::new();
		tbl.insert("from", Item::Value(Value::from(from)));
		tbl.insert("to", Item::Value(Value::from(to)));
		ensure_array_of_tables(&mut self.doc, "edges").push(tbl);
		self.dirty = true;
		true
	}

	pub fn remove_edges(&mut self, pairs: &[(String, String)]) -> usize {
		if pairs.is_empty() {
			return 0;
		}
		let before = self.parsed.edges.len();
		self.parsed
			.edges
			.retain(|e| !pairs.iter().any(|(f, t)| f == &e.from && t == &e.to));
		let removed = before - self.parsed.edges.len();
		if removed > 0 {
			if let Some(arr) = self.doc.get_mut("edges").and_then(Item::as_array_of_tables_mut) {
				arr.retain(|tbl| {
					let f = tbl.get("from").and_then(Item::as_str).unwrap_or("");
					let t = tbl.get("to").and_then(Item::as_str).unwrap_or("");
					!pairs.iter().any(|(pf, pt)| pf == f && pt == t)
				});
			}
			self.dirty = true;
		}
		removed
	}

	/// Patch a single node property while preserving whether the node used `[nodes.properties]`
	/// subtable syntax or dotted `properties.key = ...` syntax.
	pub fn set_node_property(&mut self, node_id: &str, key: &str, value: toml::Value) -> Result<(), String> {
		let Some(node) = self.parsed.nodes.iter_mut().find(|n| n.id == node_id) else {
			return Err(format!("node not found: {node_id}"));
		};
		node.properties.insert(key.to_string(), value.clone());
		let Some(tbl) = find_table_by_id_mut(&mut self.doc, "nodes", node_id) else {
			return Err(format!("node table not found in TOML AST: {node_id}"));
		};
		let edit_val = to_toml_edit_value(&value);
		match tbl.get_mut("properties") {
			Some(Item::Table(props)) => {
				if let Some(existing) = props.get_mut(key) {
					replace_item_value_preserving_decor(existing, edit_val);
				} else {
					props.insert(key, Item::Value(edit_val));
				}
			}
			Some(Item::Value(Value::InlineTable(props))) => {
				if let Some(existing) = props.get_mut(key) {
					let decor = existing.decor().clone();
					*existing = edit_val;
					*existing.decor_mut() = decor;
				} else {
					props.insert(key, edit_val);
				}
			}
			Some(_) | None => {
				let mut props = Table::new();
				props.insert(key, Item::Value(edit_val));
				tbl.insert("properties", Item::Table(props));
			}
		}
		self.dirty = true;
		Ok(())
	}

	pub fn remove_node_property(&mut self, node_id: &str, key: &str) -> bool {
		let Some(node) = self.parsed.nodes.iter_mut().find(|n| n.id == node_id) else {
			return false;
		};
		let removed = node.properties.remove(key).is_some();
		if removed {
			if let Some(tbl) = find_table_by_id_mut(&mut self.doc, "nodes", node_id) {
				if let Some(Item::Table(props)) = tbl.get_mut("properties") {
					props.remove(key);
				} else if let Some(Item::Value(Value::InlineTable(props))) = tbl.get_mut("properties") {
					props.remove(key);
				}
			}
			self.dirty = true;
		}
		removed
	}

	pub fn upsert_group(&mut self, group: FlowgraphGroupDef) {
		if let Some(existing) = self.parsed.groups.iter_mut().find(|g| g.id == group.id) {
			*existing = group.clone();
		} else {
			self.parsed.groups.push(group.clone());
		}

		let mut nids = Array::new();
		for id in &group.node_ids {
			nids.push(id.as_str());
		}
		if let Some(tbl) = find_table_by_id_mut(&mut self.doc, "groups", &group.id) {
			if let Some(label) = &group.label {
				tbl.insert("label", Item::Value(Value::from(label.as_str())));
			}
			tbl.insert("node_ids", Item::Value(Value::Array(nids)));
			if let Some(color) = &group.color {
				tbl.insert("color", Item::Value(Value::from(color.as_str())));
			}
			return;
		}
		let mut tbl = Table::new();
		tbl.insert("id", Item::Value(Value::from(group.id.as_str())));
		if let Some(label) = &group.label {
			tbl.insert("label", Item::Value(Value::from(label.as_str())));
		}
		tbl.insert("node_ids", Item::Value(Value::Array(nids)));
		if let Some(color) = &group.color {
			tbl.insert("color", Item::Value(Value::from(color.as_str())));
		}
		ensure_array_of_tables(&mut self.doc, "groups").push(tbl);
		self.dirty = true;
	}

	pub fn remove_group(&mut self, group_id: &str) -> bool {
		let before = self.parsed.groups.len();
		self.parsed.groups.retain(|g| g.id != group_id);
		let removed = before != self.parsed.groups.len();
		if removed {
			if let Some(arr) = self.doc.get_mut("groups").and_then(Item::as_array_of_tables_mut) {
				arr.retain(|t| t.get("id").and_then(Item::as_str) != Some(group_id));
			}
			self.dirty = true;
		}
		removed
	}
}

fn replace_item_value_preserving_decor(item: &mut Item, mut new_val: Value) {
	if let Some(old_val) = item.as_value() {
		*new_val.decor_mut() = old_val.decor().clone();
	}
	*item = Item::Value(new_val);
}

fn find_table_by_id_mut<'a>(doc: &'a mut DocumentMut, section: &str, id: &str) -> Option<&'a mut Table> {
	let arr = doc.get_mut(section)?.as_array_of_tables_mut()?;
	for i in 0..arr.len() {
		if arr.get(i).and_then(|t| t.get("id")).and_then(Item::as_str) == Some(id) {
			return arr.get_mut(i);
		}
	}
	None
}

fn ensure_array_of_tables<'a>(doc: &'a mut DocumentMut, section: &str) -> &'a mut ArrayOfTables {
	let needs = !doc.get(section).is_some_and(Item::is_array_of_tables);
	if needs {
		doc.insert(section, Item::ArrayOfTables(ArrayOfTables::new()));
	}
	doc.get_mut(section)
		.and_then(Item::as_array_of_tables_mut)
		.expect("array of tables just inserted")
}

fn position_array(pos: [f64; 2]) -> Value {
	let mut arr = Array::new();
	arr.push_formatted(Value::Float(Formatted::new(pos[0])));
	arr.push_formatted(Value::Float(Formatted::new(pos[1])));
	Value::Array(arr)
}

fn to_toml_edit_value(v: &toml::Value) -> Value {
	match v {
		toml::Value::String(s) => Value::from(s.as_str()),
		toml::Value::Integer(i) => Value::from(*i),
		toml::Value::Float(f) => Value::from(*f),
		toml::Value::Boolean(b) => Value::from(*b),
		toml::Value::Datetime(dt) => dt.to_string().parse::<Value>().unwrap_or_else(|_| Value::from(dt.to_string())),
		toml::Value::Array(items) => {
			let mut arr = Array::new();
			for it in items {
				arr.push(to_toml_edit_value(it));
			}
			Value::Array(arr)
		}
		toml::Value::Table(tbl) => {
			let mut it = InlineTable::new();
			for (k, val) in tbl {
				it.insert(k, to_toml_edit_value(val));
			}
			Value::InlineTable(it)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn collect_flowgraph_files(root: &Path, out: &mut Vec<PathBuf>) {
		let Ok(rd) = std::fs::read_dir(root) else {
			return;
		};
		for entry in rd.flatten() {
			let p = entry.path();
			if p.is_dir() {
				collect_flowgraph_files(&p, out);
			} else if p.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.ends_with(".flowgraph.toml")) {
				out.push(p);
			}
		}
	}

	fn comment_lines(s: &str) -> Vec<&str> {
		s.lines().filter(|l| l.trim_start().starts_with('#')).collect()
	}

	fn verify_roundtrip_file(path: &Path) {
		let raw = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
		let mut doc = FlowgraphDocument::parse(&raw, Some(path))
			.unwrap_or_else(|e| panic!("parse {}: {e:?}", path.display()));

		// 1. No-op roundtrip must be byte-identical (and parsed AST render matches LF-normalized input).
		let noop = doc.to_toml_validated().unwrap_or_else(|e| panic!("validate noop {}: {e:?}", path.display()));
		assert_eq!(noop, raw, "no-op roundtrip drifted for {}", path.display());
		assert_eq!(doc.render_doc_lf(), raw.replace("\r\n", "\n"), "toml_edit LF AST drifted for {}", path.display());

		// 2. Surgical position edit must preserve ALL comments and structural counts.
		let orig_comments = comment_lines(&raw);
		let orig_nodes = doc.parsed.nodes.len();
		let orig_edges = doc.parsed.edges.len();
		let orig_groups = doc.parsed.groups.len();
		let orig_instances = doc.parsed.instances.len();
		let orig_library_uses = doc.parsed.meta.as_ref().and_then(|m| m.library_uses.clone());

		if let Some(first_id) = doc.parsed.nodes.first().map(|n| n.id.clone()) {
			let old_pos = doc.parsed.nodes[0].position.unwrap_or([0.0, 0.0]);
			let new_pos = [old_pos[0] + 12.0, old_pos[1] + 24.0];
			assert!(doc.set_node_position(&first_id, new_pos), "set_node_position {}", path.display());
			let edited = doc.to_toml_validated().unwrap_or_else(|e| panic!("validate edited {}: {e:?}", path.display()));
			assert_eq!(comment_lines(&edited), orig_comments, "comments lost in {}", path.display());
			let reparsed = parse_flowgraph_file(&edited, Some(path)).unwrap();
			assert_eq!(reparsed.nodes.len(), orig_nodes);
			assert_eq!(reparsed.edges.len(), orig_edges);
			assert_eq!(reparsed.groups.len(), orig_groups);
			assert_eq!(reparsed.instances.len(), orig_instances);
			assert_eq!(reparsed.meta.as_ref().and_then(|m| m.library_uses.clone()), orig_library_uses);
			assert_eq!(reparsed.nodes[0].position, Some(new_pos));
		}
	}

	#[test]
	fn roundtrip_all_repo_flowgraphs() {
		let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
		let mut files = Vec::new();
		collect_flowgraph_files(&manifest.join("flowgraph.example"), &mut files);
		collect_flowgraph_files(&manifest.join("flowgraph.local"), &mut files);
		files.sort();
		assert!(files.len() >= 60, "expected >= 60 repo flowgraphs, found {}", files.len());
		for path in &files {
			verify_roundtrip_file(path);
		}
		eprintln!("Lossless roundtrip verified across {} repo .flowgraph.toml files.", files.len());
	}

	#[test]
	fn roundtrip_user_production_profile_readonly() {
		let Some(appdata) = std::env::var_os("APPDATA") else {
			return;
		};
		let prod_dir = PathBuf::from(appdata)
			.join("UN Virtual Avatar Connect/profiles/un-virtual-avatar-connect/flowgraph.local");
		if !prod_dir.is_dir() {
			return;
		}
		let mut files = Vec::new();
		collect_flowgraph_files(&prod_dir, &mut files);
		files.sort();
		for path in &files {
			verify_roundtrip_file(path);
		}
		eprintln!("Lossless roundtrip verified (read-only) across {} production profile .flowgraph.toml files.", files.len());
	}

	#[test]
	fn dotted_and_subtable_properties_edit_preserve_comments() {
		let sample = r##"# Header comment
[meta]
title = "Demo"
library_uses = ["modules/helper"]

# Dotted style node
[[nodes]]
id = "a"
feature = "flowgraph.literal.string"
position = [80.0, 100.0]
# Keep this comment
properties.value = "hello"

# Subtable style node
[[nodes]]
id = "b"
feature = "flowgraph.util.log"
position = [340.0, 100.0]
[nodes.properties]
prefix = "log:"

[[edges]]
from = "a:value"
to = "b:value"

[[groups]]
id = "g1"
label = "Main"
node_ids = ["a", "b"]
color = "#8dd9cd"
"##;
		let mut doc = FlowgraphDocument::parse(sample, None).unwrap();
		doc.set_node_property("a", "value", toml::Value::String("world".into())).unwrap();
		doc.set_node_property("b", "prefix", toml::Value::String("out:".into())).unwrap();
		let edited = doc.to_toml_validated().unwrap();
		assert_eq!(comment_lines(&edited), comment_lines(sample));
		assert!(edited.contains("library_uses = [\"modules/helper\"]"));
		assert!(edited.contains("value = \"world\""));
		assert!(edited.contains("prefix = \"out:\""));

		// Add & remove node/edge
		doc.add_edge("a:value", "b:extra");
		assert_eq!(doc.parsed.edges.len(), 2);
		assert_eq!(doc.remove_edges(&[("a:value".into(), "b:extra".into())]), 1);
		assert_eq!(doc.remove_nodes(&["b".into()]), 1);
		assert_eq!(doc.parsed.edges.len(), 0);
		assert_eq!(doc.parsed.groups[0].node_ids, vec!["a"]);
		let _ = doc.to_toml_validated().unwrap();
	}
}
