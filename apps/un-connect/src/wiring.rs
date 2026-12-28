//! 配線の見せ方。書いてある配線（全部のノードと接点）から、画面に出す図を作る。
//!
//! 値を決めるだけのノードは使う側の行へ、記録だけの枝は印へ畳み、使っていない接点は隠す。
//! 当たり判定もこの図で行うので、見えている所と押せる所はずれない。ファイルには触れない。

use crate::flowgraph::{can_connect, place_outside};
use std::collections::{BTreeMap, HashMap, HashSet};
use unuit::Bounds;
use unuit_flow::model::{NODE_BOTTOM_PAD, NODE_PORT_ROW_H, NODE_WARN_H, node_ports_top_offset};
use unuit_flow::{EdgeStyle, FlowNode, FlowPort, FlowScene, NodeKind, PortKind, PortSide, estimate_node_size};

pub const TITLE: f32 = 13.5;
pub const LABEL: f32 = 12.0;
pub const NOTE: f32 = 11.0;
/// 札の左右の余白。
pub const PAD: f32 = 13.0;
const VALUE_MAX: f32 = 150.0;

pub type Places = BTreeMap<String, [f32; 2]>;

/// 図を作るのに要る事。
#[derive(Clone, Debug, Default)]
pub struct Look {
	/// すべてのノードと接点を、そのまま出す。
	pub detail: bool,
	/// 値を決めるだけのノードと、その値。
	pub values: HashMap<String, String>,
	/// ノードに書いてある値。題の下に添える。
	pub notes: HashMap<String, String>,
	/// 記録に書くだけのノード。
	pub logs: HashSet<String>,
	/// 記録へ畳んだ所の印。
	pub record: String,
}

/// いま広げて見せるノード。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opened {
	pub node: Option<String>,
	/// 引いている線の元。
	pub wire: Option<(String, String, PortSide)>,
	/// 線を引いて重ねているノード。つなげる接点だけを広げる。
	pub over: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct View {
	pub scene: FlowScene,
	/// 畳んだノードと、それを見せているノード。
	pub folded: BTreeMap<String, String>,
}

/// 畳むノードを決める。問題のあるノードと、ほかの配線につながる物と、いま選んでいる物は畳まない。
fn fold(full: &FlowScene, look: &Look, opened: &Opened) -> BTreeMap<String, String> {
	let mut to: BTreeMap<String, String> = BTreeMap::new();
	if look.detail {
		return to;
	}
	let plain: HashSet<&str> = full.nodes.iter().filter(|n| n.kind != NodeKind::Portal).map(|n| n.id.as_str()).collect();
	let has_exec = |n: &FlowNode| n.inputs.iter().chain(&n.outputs).any(|p| p.kind == PortKind::Exec);
	loop {
		let before = to.len();
		for node in full.nodes.iter().filter(|n| plain.contains(n.id.as_str()) && n.active && n.warning.is_none() && opened.node.as_ref() != Some(&n.id)) {
			if to.contains_key(&node.id) {
				continue;
			}
			let mut out = full.edges.iter().filter(|e| e.from_node == node.id).peekable();
			let host = if look.logs.contains(&node.id) {
				let ends = out.all(|e| to.contains_key(&e.to_node));
				let source = full.edges.iter().find(|e| {
					e.to_node == node.id && plain.contains(e.from_node.as_str()) && node.inputs.iter().any(|p| p.name == e.to_port && p.kind == PortKind::Exec)
				});
				// ほかの配線から来る線があれば、行き先が見えなくなるので畳まない。
				let outside = full.edges.iter().any(|e| e.to_node == node.id && !plain.contains(e.from_node.as_str()));
				source.filter(|_| ends && !outside).map(|e| e.from_node.clone())
			} else if out.peek().is_none() || has_exec(node) {
				None
			} else if look.values.contains_key(&node.id) {
				let edges: Vec<_> = out.collect();
				let fine = edges.iter().all(|e| plain.contains(e.to_node.as_str()) && e.style != EdgeStyle::TypeMismatch);
				// 見えているノードがあれば、そちらに値を出す。
				let shown = edges.iter().find(|e| !look.logs.contains(&e.to_node)).or(edges.first());
				shown.filter(|_| fine).map(|e| e.to_node.clone())
			} else {
				// 記録へ渡すために形を変えるだけのノード。
				let first = out.peek().map(|e| e.to_node.clone());
				let outside = full.edges.iter().any(|e| e.to_node == node.id && !plain.contains(e.from_node.as_str()));
				first.filter(|_| out.all(|e| to.contains_key(&e.to_node)) && !outside)
			};
			if let Some(host) = host {
				to.insert(node.id.clone(), host);
			}
		}
		if to.len() == before {
			break;
		}
	}
	// 畳んだ先も畳まれていれば、見えているノードまでたどる。輪になっていれば畳まない。
	let ids: Vec<String> = to.keys().cloned().collect();
	let mut out = BTreeMap::new();
	for id in ids {
		let mut host = &to[&id];
		let mut steps = 0;
		while let Some(next) = to.get(host).filter(|_| steps <= to.len()) {
			host = next;
			steps += 1;
		}
		if steps <= to.len() {
			out.insert(id, host.clone());
		}
	}
	out
}

pub fn view(full: &FlowScene, look: &Look, opened: &Opened, places: Option<&Places>) -> View {
	let folded = fold(full, look, opened);
	let mut nodes = Vec::with_capacity(full.nodes.len());
	for node in full.nodes.iter().filter(|n| !folded.contains_key(&n.id)) {
		let mut n = node.clone();
		// 消すと試すは右の欄にある。札には、名前と中身だけを置く。
		(n.deletable, n.can_trigger) = (false, false);
		n.subtitle = look.notes.get(&n.id).or(look.values.get(&n.id)).map(|v| one_line(v)).unwrap_or_default();
		if let Some(at) = places.and_then(|p| p.get(&n.id)) {
			n.pos = *at;
		}
		if !look.detail && n.kind != NodeKind::Portal {
			let mut used: HashSet<(String, PortSide)> = HashSet::new();
			for e in &full.edges {
				if e.to_node == n.id {
					let value = look.values.get(&e.from_node).filter(|_| folded.contains_key(&e.from_node));
					if let (Some(value), Some(port)) = (value, n.inputs.iter_mut().find(|p| p.name == e.to_port)) {
						let value = one_line(value);
						port.badge = Some(port.badge.take().map_or(value.clone(), |had| format!("{had}, {value}")));
					}
					used.insert((e.to_port.clone(), PortSide::Input));
				}
				if e.from_node == n.id {
					let Some(port) = n.outputs.iter_mut().find(|p| p.name == e.from_port) else { continue };
					if !folded.contains_key(&e.to_node) {
						used.insert((e.from_port.clone(), PortSide::Output));
					} else if port.kind == PortKind::Exec {
						port.badge = Some(look.record.clone());
						used.insert((e.from_port.clone(), PortSide::Output));
					}
				}
			}
			let all = used.is_empty() || opened.node.as_ref() == Some(&n.id);
			// 引いている線の元は、引き終えるまで隠さない。
			let pulled = |port: &FlowPort| opened.wire.as_ref().is_some_and(|w| w.0 == n.id && w.1 == port.name && w.2 == port.side);
			let over = opened.over.as_ref() == Some(&n.id);
			let fits = |port: &FlowPort| {
				over && opened.wire.as_ref().is_some_and(|(from, name, side)| {
					*side != port.side
						&& match side {
							PortSide::Output => can_connect(full, from, name, &n.id, &port.name),
							PortSide::Input => can_connect(full, &n.id, &port.name, from, name),
						}
						.allowed
				})
			};
			let tidy = |ports: &[FlowPort]| -> Vec<FlowPort> {
				let mut ports: Vec<FlowPort> =
					ports.iter().filter(|p| all || used.contains(&(p.name.clone(), p.side)) || fits(p) || pulled(p)).cloned().collect();
				// 動く順、線、値、使っていない接点の順。広げても、つながっている行は動かない。
				ports.sort_by_key(|p| match () {
					_ if !used.contains(&(p.name.clone(), p.side)) => 3,
					_ if p.kind == PortKind::Exec => 0,
					_ if p.badge.is_none() => 1,
					_ => 2,
				});
				ports
			};
			(n.inputs, n.outputs) = (tidy(&n.inputs), tidy(&n.outputs));
		}
		n.size = Some(size_of(&n));
		nodes.push(n);
	}
	let shown: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
	let edges: Vec<_> = full.edges.iter().filter(|e| shown.contains(e.from_node.as_str()) && shown.contains(e.to_node.as_str())).cloned().collect();
	let groups = full.groups.iter().filter(|g| g.node_ids.iter().any(|id| shown.contains(id.as_str()))).cloned().collect();
	// 広げたノードは、ほかの札の上に出す。
	nodes.sort_by_key(|n| opened.node.as_ref() == Some(&n.id) || opened.over.as_ref() == Some(&n.id));
	place_outside(&mut nodes, &edges);
	View { scene: FlowScene { nodes, edges, groups }, folded }
}

fn one_line(text: &str) -> String {
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 文字の幅の見積もり。札の大きさは描く前に決まっていなければならない。
fn width(text: &str, size: f32) -> f32 {
	text.chars().map(|c| if c.is_ascii() { 0.57 } else { 1.0 }).sum::<f32>() * size
}

fn size_of(n: &FlowNode) -> [f32; 2] {
	let mut w = width(&n.title, TITLE) * 1.06 + 4.0 + PAD * 2.0 + if n.can_open_graph { 22.0 } else { 0.0 };
	w = w.max(width(&n.subtitle, NOTE).min(190.0) + PAD * 2.0);
	w = w.max(n.chips.iter().map(|c| width(&c.0, NOTE) + PAD * 2.0 + 12.0).fold(0.0, f32::max));
	let rows = n.inputs.len().max(n.outputs.len());
	for i in 0..rows {
		let left = n.inputs.get(i).map_or(0.0, |p| {
			let name = if p.kind == PortKind::Exec { 0.0 } else { width(&p.label, LABEL) };
			name + p.badge.as_ref().map_or(0.0, |v| 12.0 + width(v, LABEL).min(VALUE_MAX))
		});
		let right = n.outputs.get(i).map_or(0.0, |p| width(&p.label, LABEL) + p.badge.as_ref().map_or(0.0, |b| 14.0 + width(b, NOTE)));
		w = w.max(left + right + PAD * 2.0 + if left > 0.0 && right > 0.0 { 18.0 } else { 0.0 });
	}
	let mut h = node_ports_top_offset(n) + rows as f32 * NODE_PORT_ROW_H + NODE_BOTTOM_PAD;
	if n.warning.is_some() {
		h += NODE_WARN_H;
	}
	[w.clamp(128.0, 330.0).round(), h]
}

fn meet(a: [f32; 4], b: [f32; 4]) -> bool {
	a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// 札か枠が重なって、読めないか。
pub fn crowded(scene: &FlowScene) -> bool {
	let own: Vec<(&str, [f32; 4])> = scene
		.nodes
		.iter()
		.filter(|n| n.kind != NodeKind::Portal)
		.map(|n| {
			let s = estimate_node_size(n);
			(n.id.as_str(), [n.pos[0], n.pos[1], n.pos[0] + s[0], n.pos[1] + s[1]])
		})
		.collect();
	// くっついた札も、線が読めないので重なりと同じに扱う。
	let near = |b: [f32; 4]| [b[0] - 14.0, b[1] - 6.0, b[2] + 14.0, b[3] + 6.0];
	if own.iter().enumerate().any(|(i, a)| own[i + 1..].iter().any(|b| meet(near(a.1), b.1))) {
		return true;
	}
	let frames: Vec<(&Vec<String>, [f32; 4])> = scene
		.groups
		.iter()
		.filter_map(|g| {
			let boxes = own.iter().filter(|n| g.node_ids.iter().any(|id| id == n.0)).map(|n| n.1);
			let b = boxes.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
			Some((&g.node_ids, [b[0] - FRAME[0], b[1] - FRAME[1], b[2] + FRAME[2], b[3] + FRAME[3]]))
		})
		.collect();
	let apart = |a: &[String], b: &[String]| !a.iter().any(|id| b.contains(id));
	frames.iter().enumerate().any(|(i, (ids, frame))| {
		own.iter().any(|(id, b)| !ids.iter().any(|x| x == id) && meet(*frame, *b)) || frames[i + 1..].iter().any(|(other, f)| apart(ids, other) && meet(*frame, *f))
	})
}

/// 並べる物。ノードか、枠ごとのまとまり。
struct Item {
	w: f32,
	h: f32,
	/// 動く順に加わるか。加わらない物は、使う所のすぐ手前に置く。
	runs: bool,
}

struct Link {
	from: usize,
	to: usize,
	exec: bool,
}

const COLUMN_GAP: f32 = 60.0;
const ROW_GAP: f32 = 26.0;
const FRAME: [f32; 4] = [22.0, 44.0, 22.0, 22.0];

/// 左から右へ、動く順に並べる。動く順の線がなるべくまっすぐになるようにする。
pub fn arrange(scene: &FlowScene) -> Places {
	let nodes: Vec<&FlowNode> = scene.nodes.iter().filter(|n| n.kind != NodeKind::Portal).collect();
	let index: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
	let links: Vec<Link> = scene
		.edges
		.iter()
		.filter_map(|e| {
			let (from, to) = (*index.get(e.from_node.as_str())?, *index.get(e.to_node.as_str())?);
			let exec = nodes[from].outputs.iter().any(|p| p.name == e.from_port && p.kind == PortKind::Exec);
			(from != to).then_some(Link { from, to, exec })
		})
		.collect();

	// 同じノードを持つ枠は、ひとまとまりにする。
	let mut home: Vec<usize> = (0..nodes.len()).collect();
	let mut framed = vec![false; nodes.len()];
	for group in &scene.groups {
		let inside: Vec<usize> = group.node_ids.iter().filter_map(|id| index.get(id.as_str()).copied()).collect();
		let Some(&first) = inside.first() else { continue };
		for &i in &inside {
			framed[i] = true;
			let (old, new) = (home[i], home[first]);
			home.iter_mut().filter(|h| **h == old).for_each(|h| *h = new);
		}
	}
	let mut parts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
	for (i, h) in home.iter().enumerate() {
		parts.entry(*h).or_default().push(i);
	}
	let mut part_of = vec![0; nodes.len()];
	let mut within = vec![[0.0f32; 2]; nodes.len()];
	let mut blocks = Vec::new();
	for (at, members) in parts.values().enumerate() {
		let local: HashMap<usize, usize> = members.iter().enumerate().map(|(k, i)| (*i, k)).collect();
		let items: Vec<Item> = members
			.iter()
			.map(|&i| {
				let [w, h] = estimate_node_size(nodes[i]);
				Item { w, h, runs: links.iter().any(|l| l.exec && (l.from == i || l.to == i)) }
			})
			.collect();
		let inner: Vec<Link> = links.iter().filter_map(|l| Some(Link { from: *local.get(&l.from)?, to: *local.get(&l.to)?, exec: l.exec })).collect();
		let spots = flow_out(&items, &inner);
		let frame = if framed[members[0]] { FRAME } else { [0.0; 4] };
		let (mut w, mut h) = (0.0f32, 0.0f32);
		for ((&i, spot), item) in members.iter().zip(&spots).zip(&items) {
			part_of[i] = at;
			within[i] = [spot[0] + frame[0], spot[1] + frame[1]];
			(w, h) = (w.max(within[i][0] + item.w + frame[2]), h.max(within[i][1] + item.h + frame[3]));
		}
		blocks.push(Item { w, h, runs: items.iter().any(|i| i.runs) });
	}
	let between: Vec<Link> = links
		.iter()
		.map(|l| Link { from: part_of[l.from], to: part_of[l.to], exec: l.exec })
		.filter(|l| l.from != l.to)
		.collect();
	let at = flow_out(&blocks, &between);
	nodes
		.iter()
		.enumerate()
		.map(|(i, n)| {
			let block = at[part_of[i]];
			(n.id.clone(), [0, 1].map(|k| (80.0 + block[k] + within[i][k]).round()))
		})
		.collect()
}

/// 列に分け、つながる相手と高さをそろえる。
fn flow_out(items: &[Item], links: &[Link]) -> Vec<[f32; 2]> {
	let n = items.len();
	// 輪を作る線は、並べる順には使わない。
	let mut state = vec![0u8; n];
	let mut order = Vec::with_capacity(n);
	let mut forward = vec![true; links.len()];
	let fed: HashSet<usize> = links.iter().map(|l| l.to).collect();
	let starts = (0..n).filter(|i| !fed.contains(i)).chain((0..n).filter(|i| fed.contains(i)));
	for start in starts.collect::<Vec<_>>() {
		let mut stack = vec![(start, 0)];
		while let Some((i, next)) = stack.pop() {
			if next == 0 {
				if state[i] != 0 {
					continue;
				}
				state[i] = 1;
			}
			match (next..links.len()).find(|&k| links[k].from == i && state[links[k].to] != 2) {
				Some(k) if state[links[k].to] == 1 => {
					forward[k] = false;
					stack.push((i, k + 1));
				}
				Some(k) => {
					stack.push((i, k + 1));
					stack.push((links[k].to, 0));
				}
				None => {
					state[i] = 2;
					order.push(i);
				}
			}
		}
	}
	order.reverse();
	let links: Vec<&Link> = links.iter().zip(forward).filter(|(_, on)| *on).map(|(l, _)| l).collect();
	let mut column = vec![0usize; n];
	for &i in &order {
		for l in links.iter().filter(|l| l.from == i) {
			column[l.to] = column[l.to].max(column[i] + 1);
		}
	}
	for &i in order.iter().rev().filter(|&&i| !items[i].runs) {
		if let Some(next) = links.iter().filter(|l| l.from == i).map(|l| column[l.to]).min() {
			column[i] = next - 1;
		}
	}

	let count = column.iter().max().map_or(0, |c| c + 1);
	let mut columns: Vec<Vec<usize>> = vec![Vec::new(); count];
	order.iter().for_each(|&i| columns[column[i]].push(i));
	let mut y: Vec<Option<f32>> = vec![None; n];
	for _ in 0..6 {
		for members in &mut columns {
			// 動く順の相手に、上端をそろえたい。
			let mut wish: Vec<(usize, f32)> = members
				.iter()
				.map(|&i| {
					let (mut sum, mut all) = (0.0, 0.0);
					for l in &links {
						let other = if l.to == i { l.from } else if l.from == i { l.to } else { continue };
						if let Some(at) = y[other] {
							let w = if l.exec { if l.to == i { 8.0 } else { 3.0 } } else { 1.0 };
							(sum, all) = (sum + at * w, all + w);
						}
					}
					(i, if all > 0.0 { sum / all } else { y[i].unwrap_or(0.0) })
				})
				.collect();
			wish.sort_by(|a, b| a.1.total_cmp(&b.1));
			// 順を保ち、重ならない範囲で、望む高さからのずれを最も小さくする。
			let mut top = 0.0;
			let mut runs: Vec<(f32, f32, usize)> = Vec::new();
			let mut tops = Vec::new();
			for &(i, want) in &wish {
				tops.push(top);
				let weight = if items[i].runs { 4.0 } else { 1.0 };
				runs.push((want - top, weight, 1));
				while let [.., a, b] = runs[..] {
					if a.0 <= b.0 {
						break;
					}
					runs.truncate(runs.len() - 2);
					runs.push(((a.0 * a.1 + b.0 * b.1) / (a.1 + b.1), a.1 + b.1, a.2 + b.2));
				}
				top += items[i].h + ROW_GAP;
			}
			let shifts = runs.iter().flat_map(|r| std::iter::repeat_n(r.0, r.2));
			for ((&(i, _), top), shift) in wish.iter().zip(&tops).zip(shifts) {
				y[i] = Some(top + shift);
			}
			*members = wish.iter().map(|w| w.0).collect();
		}
	}
	let least = y.iter().flatten().copied().fold(f32::INFINITY, f32::min);
	let mut x = 0.0;
	let mut out = vec![[0.0; 2]; n];
	for members in &columns {
		for &i in members {
			out[i] = [x, y[i].unwrap_or(0.0) - least];
		}
		x += members.iter().map(|&i| items[i].w).fold(0.0, f32::max) + COLUMN_GAP;
	}
	out
}

/// 開いた時に、題が読めないほど縮めない。入りきらない時は、左の始まりから見せる。
pub fn keep_readable(viewport: &mut unuit_flow::Viewport, canvas: Bounds, scene: &FlowScene) {
	const SMALLEST: f32 = 0.33;
	const EDGE: f32 = 48.0;
	if viewport.zoom >= SMALLEST {
		return;
	}
	let Some(first) = scene.nodes.iter().min_by(|a, b| a.pos[0].total_cmp(&b.pos[0])) else { return };
	viewport.zoom = SMALLEST;
	let middle = first.pos[1] + estimate_node_size(first)[1] * 0.5;
	viewport.pan = [first.pos[0] - EDGE / SMALLEST, middle - canvas.h * 0.5 / SMALLEST];
}

type Point = [f32; 2];

/// 線がよける物。`cards` は必ず、`titles`（枠の名前）はできるだけよける。左上と右下で持つ。
pub struct Around {
	pub cards: Vec<[f32; 4]>,
	pub titles: Vec<[f32; 4]>,
}

impl Around {
	/// 縦か横の線分が、いくつの札を通るか。枠の名前は軽く数える。
	fn hits(&self, a: Point, b: Point) -> f32 {
		let line = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
		let over = |boxes: &[[f32; 4]]| boxes.iter().filter(|c| meet(line, **c)).count() as f32;
		over(&self.cards) + over(&self.titles) * 0.06
	}

	/// 札にぶつかるか。
	pub fn blocks(&self, path: &[Point]) -> bool {
		path.windows(2).any(|s| {
			let steps = ((s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]) / 6.0).ceil().max(1.0) as usize;
			(0..=steps).any(|i| {
				let p = [0, 1].map(|k| s[0][k] + (s[1][k] - s[0][k]) * i as f32 / steps as f32);
				self.cards.iter().any(|c| p[0] > c[0] && p[0] < c[2] && p[1] > c[1] && p[1] < c[3])
			})
		})
	}

	/// 口から口への線。まっすぐ行って札の裏を通る時だけ、回り道をする。
	pub fn wire(&self, a: Point, b: Point, z: f32, slot: f32, ortho: bool) -> Vec<Point> {
		let plain = route(a, b, z, ortho);
		if !self.blocks(&plain) {
			return plain;
		}
		let path = self.detour(a, b, z, slot);
		if ortho { path } else { rounded(&path, 26.0 * z) }
	}

	/// `x` から `way` の向きに、`span` の高さを縦に通れるすき間を探し、線を置く所を返す。
	fn gap(&self, x: f32, way: f32, span: [f32; 2], z: f32, slot: f32) -> f32 {
		let (narrow, wide) = (16.0 * z, 48.0 * z);
		let (top, bottom) = (span[0].min(span[1]), span[0].max(span[1]));
		let met = |near: f32, w: f32| {
			let far = near + way * w;
			self.cards.iter().find(|c| meet([near.min(far), top, near.max(far), bottom], **c))
		};
		let mut near = x + way * 3.0 * z;
		while let Some(c) = met(near, narrow) {
			near = if way > 0.0 { c[2] } else { c[0] } + way * 3.0 * z;
		}
		let w = [wide, 32.0 * z].into_iter().find(|w| met(near, *w).is_none()).unwrap_or(narrow);
		near + way * w * (0.3 + 0.4 * slot)
	}

	/// 札にぶつかる線の、すき間を通る道。`slot`（0〜1）で、並ぶ線を少しずつずらす。
	fn detour(&self, a: Point, b: Point, z: f32, slot: f32) -> Vec<Point> {
		let clear = (6.0 + 12.0 * slot) * z;
		let lanes = self.cards.iter().flat_map(|c| [c[1] - clear, c[3] + clear]).chain([a[1], b[1]]);
		let mut best: Option<(f32, [Point; 6])> = None;
		for y in lanes {
			let up = (y - a[1]).abs() + (y - b[1]).abs();
			if best.as_ref().is_some_and(|(cost, _)| up >= *cost) {
				continue;
			}
			let (out, back) = (self.gap(a[0], 1.0, [a[1], y], z, slot), self.gap(b[0], -1.0, [y, b[1]], z, slot));
			let path = [a, [out, a[1]], [out, y], [back, y], [back, b[1]], b];
			let long: f32 = path.windows(2).map(|s| (s[1][0] - s[0][0]).abs() + (s[1][1] - s[0][1]).abs()).sum();
			let hits: f32 = path.windows(2).map(|s| self.hits(s[0], s[1])).sum();
			let cost = long + hits * 4000.0 * z;
			if best.as_ref().is_none_or(|(old, _)| cost < *old) {
				best = Some((cost, path));
			}
		}
		best.map_or_else(|| vec![a, b], |(_, path)| path.to_vec())
	}
}

/// 線の通り道。右から左へ戻る線は、札をよけて回り込む。
pub fn route(a: [f32; 2], b: [f32; 2], z: f32, ortho: bool) -> Vec<[f32; 2]> {
	let back = b[0] < a[0] + 16.0 * z;
	if ortho {
		if !back {
			let x = (a[0] + b[0]) * 0.5;
			return vec![a, [x, a[1]], [x, b[1]], b];
		}
		let (pad, y) = (24.0 * z, (a[1] + b[1]) * 0.5 + if b[1] >= a[1] { 36.0 } else { -36.0 } * z);
		return vec![a, [a[0] + pad, a[1]], [a[0] + pad, y], [b[0] - pad, y], [b[0] - pad, b[1]], b];
	}
	if !back && (a[1] - b[1]).abs() < 0.5 {
		return vec![a, b];
	}
	let d = ((b[0] - a[0]).abs() * 0.5).max(26.0 * z);
	let lift = if back { 54.0 * z * if b[1] >= a[1] { 1.0 } else { -1.0 } } else { 0.0 };
	let (p1, p2) = ([a[0] + d, a[1] + lift], [b[0] - d, b[1] - lift]);
	let steps = (((b[0] - a[0]).hypot(b[1] - a[1]) / 14.0) as usize).clamp(14, 40);
	(0..=steps)
		.map(|i| {
			let t = i as f32 / steps as f32;
			let u = 1.0 - t;
			let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
			[0, 1].map(|j| k[0] * a[j] + k[1] * p1[j] + k[2] * p2[j] + k[3] * b[j])
		})
		.collect()
}

/// 角を丸める。
fn rounded(path: &[Point], radius: f32) -> Vec<Point> {
	let mut line: Vec<Point> = Vec::with_capacity(path.len());
	for &p in path {
		if line.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 0.5) {
			line.push(p);
		}
	}
	let mut out = Vec::new();
	for (i, &p) in line.iter().enumerate() {
		if i == 0 || i + 1 == line.len() {
			out.push(p);
			continue;
		}
		let toward = |q: Point| {
			let long = (q[0] - p[0]).hypot(q[1] - p[1]);
			let k = radius.min(long * 0.5) / long;
			[p[0] + (q[0] - p[0]) * k, p[1] + (q[1] - p[1]) * k]
		};
		let (from, to) = (toward(line[i - 1]), toward(line[i + 1]));
		for step in 0..=6 {
			let t = step as f32 / 6.0;
			let u = 1.0 - t;
			out.push([0, 1].map(|k| u * u * from[k] + 2.0 * u * t * p[k] + t * t * to[k]));
		}
	}
	out
}

/// 新しいノードの置き場所。見えている範囲で、`want` にいちばん近い空きを選ぶ。
pub fn free_spot(scene: &FlowScene, want: [f32; 2], seen: [f32; 4]) -> [f32; 2] {
	const SIZE: [f32; 2] = [200.0, 130.0];
	const STEP: f32 = 20.0;
	let taken: Vec<[f32; 4]> = scene
		.nodes
		.iter()
		.map(|n| {
			let s = estimate_node_size(n);
			[n.pos[0] - 24.0, n.pos[1] - 24.0, n.pos[0] + s[0] + 24.0, n.pos[1] + s[1] + 24.0]
		})
		.collect();
	let free = |p: [f32; 2]| !taken.iter().any(|t| meet(*t, [p[0], p[1], p[0] + SIZE[0], p[1] + SIZE[1]]));
	let far = |p: [f32; 2]| (p[0] - want[0]).hypot(p[1] - want[1]);
	let spots = |from: f32, to: f32| (0..=((to - from).max(0.0) / STEP).min(200.0) as usize).map(move |i| from + i as f32 * STEP);
	let inside = spots(seen[0], seen[2] - SIZE[0]).flat_map(|x| spots(seen[1], seen[3] - SIZE[1]).map(move |y| [x, y]));
	let best = inside.chain([want]).filter(|p| free(*p)).min_by(|a, b| far(*a).total_cmp(&far(*b)));
	// 見えている範囲が埋まっていれば、全体の下に足す。
	best.unwrap_or_else(|| [want[0], taken.iter().map(|t| t[3]).fold(want[1], f32::max)])
}

/// 消すノードだけが使っていた、畳んだノード。残すと、見えない所に取り残される。
pub fn left_behind(full: &FlowScene, folded: &BTreeMap<String, String>, gone: &[String]) -> Vec<String> {
	let mut all: HashSet<&str> = gone.iter().map(String::as_str).collect();
	loop {
		let next: Vec<&str> = folded
			.keys()
			.map(String::as_str)
			.filter(|id| !all.contains(id))
			.filter(|id| {
				let given: Vec<_> = full.edges.iter().filter(|e| e.from_node == **id).collect();
				if given.is_empty() {
					// 記録は、呼ぶノードがすべて無くなれば要らない。
					let is_exec = |e: &&unuit_flow::FlowEdge| full.node(id).is_some_and(|n| n.inputs.iter().any(|p| p.name == e.to_port && p.kind == PortKind::Exec));
					full.edges.iter().filter(|e| e.to_node == **id).filter(is_exec).all(|e| all.contains(e.from_node.as_str()))
				} else {
					given.iter().all(|e| all.contains(e.to_node.as_str()))
				}
			})
			.collect();
		if next.is_empty() {
			break;
		}
		all.extend(next);
	}
	folded.keys().filter(|id| all.contains(id.as_str())).cloned().collect()
}
