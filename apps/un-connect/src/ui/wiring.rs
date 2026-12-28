//! 配線の図を描く。口の位置と札の大きさは、当たり判定と同じ計算を使う。

use super::*;
use crate::wiring::{Around, LABEL, NOTE, PAD, TITLE, route};
use std::collections::HashMap;
use unuit_flow::model::{NODE_HEADER_H, NODE_PORT_ROW_H, NODE_WARN_H, node_ports_top_offset};
use unuit_flow::{EdgeStyle, FlowNode, FlowPort, NodeKind, PortKind, PortSide, Viewport, WireRouting, estimate_node_size, port_world_pos};

/// これより小さい字は読めない。題だけを大きく出す見せ方に替える。
const LABELS_FROM: f32 = 0.62;

struct Ink {
	/// 動く順の線。
	flow: u32,
	/// きっかけ。
	start: u32,
	fail: u32,
}

/// うまくいかなかった時の出口か。
fn fails(port: &str) -> bool {
	port.contains("error") || port.contains("fail")
}

struct Drawn<'a> {
	node: &'a FlowNode,
	/// 動かしている途中なら、その場所。
	at: FlowNode,
	b: Bounds,
}

pub(super) fn draw(pt: &mut Painter<'_>, canvas: Bounds) {
	let s = pt.state;
	let (scene, ctrl) = (&s.flow_scene, &s.flow_ctrl);
	let vp = ctrl.viewport;
	let z = vp.zoom;
	let dark = pt.p.is_dark;
	let ink = if dark { Ink { flow: 0xffc9a3, start: 0x7fd8ff, fail: 0xf08a94 } } else { Ink { flow: 0xb45f1c, start: 0x0b6f9e, fail: 0xb4303f } };
	let cards: Vec<Drawn> = scene
		.nodes
		.iter()
		.map(|node| {
			// 口の位置を出すのに要るのは、場所と大きさと口だけ。
			let mut at = node.clone();
			at.pos = ctrl.effective_node_pos(node);
			let size = estimate_node_size(node);
			Drawn { node, b: vp.world_bounds_to_screen(canvas, area(at.pos[0], at.pos[1], size[0], size[1])), at }
		})
		.collect();
	let by_id: HashMap<&str, &Drawn> = cards.iter().map(|c| (c.node.id.as_str(), c)).collect();
	let end = |id: &str, side: PortSide, port: &str| -> Option<[f32; 2]> { Some(vp.world_to_screen(canvas, port_world_pos(&by_id.get(id)?.at, side, port)?)) };
	pt.with_clip(canvas, |pt| {
		pt.rect(canvas, 0.0, pt.p.bg, 1.0, 0.0);
		if ctrl.grid_snap > 0.0 && z >= LABELS_FROM {
			grid(pt, canvas, &vp);
		}
		let mut around = Around { cards: cards.iter().map(|c| [c.b.x, c.b.y, c.b.right(), c.b.bottom()]).collect(), titles: Vec::new() };
		for g in &scene.groups {
			let inside: Vec<&Drawn> = g.node_ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect();
			let Some(first) = inside.first() else { continue };
			let (mut x0, mut y0, mut x1, mut y1) = (first.b.x, first.b.y, first.b.right(), first.b.bottom());
			for c in &inside {
				(x0, y0, x1, y1) = (x0.min(c.b.x), y0.min(c.b.y), x1.max(c.b.right()), y1.max(c.b.bottom()));
			}
			let b = area(x0 - 22.0 * z, y0 - 44.0 * z, x1 - x0 + 44.0 * z, y1 - y0 + 66.0 * z);
			let color = g.color.unwrap_or(pt.p.key_primary);
			let on = ctrl.selected_group() == Some(g.id.as_str());
			let r = 16.0 * z.clamp(0.5, 1.1);
			pt.rect(b, r, color, if on { 0.11 } else { 0.05 }, 0.0);
			pt.rect(b, r, color, if on { 0.9 } else { 0.28 }, if on { 1.6 } else { 1.0 });
			let size = (12.5 * z).clamp(10.5, 14.0);
			let top = 38.0 * z;
			let h = (size * 1.6).max(top);
			let label_w = pt.text_w(&g.label, size, true).min(b.w - 20.0 * z);
			around.titles.push([b.x + 14.0 * z, b.y + top - h, b.x + 14.0 * z + label_w, b.y + top]);
			pt.text(b.x + 14.0 * z, b.y + top - h, b.w - 20.0 * z, h, size, true, mix_rgb(color, pt.p.text, 0.5), &g.label);
		}

		let chosen = ctrl.selected_nodes();
		let ortho = ctrl.wire_routing == WireRouting::Orthogonal;
		let paths: HashMap<&str, Vec<[f32; 2]>> = scene
			.edges
			.iter()
			.filter_map(|e| {
				let (a, b) = (end(&e.from_node, PortSide::Output, &e.from_port)?, end(&e.to_node, PortSide::Input, &e.to_port)?);
				// 同じ口から出る線は束ね、ほかの口の線とはずらす。
				let card = cards.iter().position(|c| c.node.id == e.from_node)?;
				let row = cards[card].node.outputs.iter().position(|p| p.name == e.from_port)?;
				Some((e.id.as_str(), around.wire(a, b, z, ((card * 3 + row) % 5) as f32 / 4.0, ortho)))
			})
			.collect();
		// 光、値の線、動く順の線の順に重ねる。光が、ほかの線を途切れさせない。
		for (exec, halo) in [(true, true), (false, false), (true, false)] {
			for e in &scene.edges {
				let Some(from) = by_id.get(e.from_node.as_str()) else { continue };
				let port = from.node.outputs.iter().find(|p| p.name == e.from_port);
				let is_exec = port.is_some_and(|p| p.kind == PortKind::Exec);
				if is_exec != exec {
					continue;
				}
				let Some(path) = paths.get(e.id.as_str()) else { continue };
				let touched = [&e.from_node, &e.to_node].into_iter().any(|id| chosen.contains(id) || ctrl.hovered_node.as_ref() == Some(id));
				let near = touched || ctrl.is_edge_selected(&e.id);
				let quiet = !chosen.is_empty() && !near;
				let pulse = from.node.live_pulse.min(1.0);
				let broken = e.style == EdgeStyle::TypeMismatch;
				let color = match e.style {
					_ if broken => pt.p.danger,
					_ if pulse > 0.02 => mix_rgb(if exec { ink.flow } else { data_color(pt, port) }, pt.p.live, pulse),
					_ if exec && fails(&e.from_port) => ink.fail,
					_ if exec => ink.flow,
					_ => data_color(pt, port),
				};
				let dash = broken || e.style == EdgeStyle::Portal;
				let k = z.clamp(0.55, 1.2);
				if halo {
					let glow: f32 = if near || pulse > 0.02 { 1.6 } else if fails(&e.from_port) { 0.35 } else { 1.0 } * if dark { 1.0 } else { 0.6 };
					let dim = if quiet { 0.35 } else { 1.0 };
					for (w, alpha) in [(9.0f32, 0.08f32), (5.0, 0.16)] {
						stroke(pt, path, w * k, color, (alpha * glow * dim).min(0.4), false);
					}
					continue;
				}
				if exec {
					let dim = if quiet { 0.4 } else { 1.0 };
					stroke(pt, path, if fails(&e.from_port) { 1.5 } else { 2.3 } * k, color, dim, dash);
				} else {
					let (w, alpha) = if near { (2.0, 1.0) } else if quiet { (1.2, 0.22) } else { (1.3, 0.58) };
					stroke(pt, path, (w * k).max(1.0), color, alpha, dash);
				}
				if pulse > 0.02 {
					let step = ((ctrl.anim_phase * 0.55).fract() * (path.len() - 1) as f32) as usize;
					let p = path[step.min(path.len() - 1)];
					pt.circle(p[0], p[1], 7.0 * k, color, 0.25, 0.0);
					pt.circle(p[0], p[1], 3.4 * k, mix_rgb(color, 0xffffff, 0.4), 1.0, 0.0);
				}
			}
		}

		let linked = scene.connected_ports();
		for c in cards.iter().filter(|c| c.b.right() >= canvas.x && c.b.x <= canvas.right() && c.b.bottom() >= canvas.y && c.b.y <= canvas.bottom()) {
			card(pt, c, z, &ink, |port| linked.contains(&(c.node.id.clone(), port.name.clone(), port.side)));
		}

		if let Some(wire) = ctrl.pending_wire() {
			if let Some(a) = end(&wire.from_node, wire.from_side, &wire.from_port) {
				let other = if wire.from_side == PortSide::Output { PortSide::Input } else { PortSide::Output };
				let target = wire.hovered_target.as_ref();
				let b = target.and_then(|(id, port, _)| end(id, other, port)).unwrap_or(vp.world_to_screen(canvas, wire.cursor_world));
				let color = match target {
					Some((_, _, true)) => pt.p.live,
					Some((_, _, false)) => pt.p.danger,
					None => pt.p.key_bright,
				};
				let (from, to) = if wire.from_side == PortSide::Output { (a, b) } else { (b, a) };
				stroke(pt, &route(from, to, z, ortho), 2.4, color, 1.0, false);
				if let (Some((_, _, false)), Some(why)) = (target, &wire.deny_reason) {
					tip(pt, canvas, [b[0] + 14.0, b[1] - 36.0], why, pt.p.danger);
				}
			}
		} else if let Some((id, name, side)) = &ctrl.hovered_port {
			let port = by_id.get(id.as_str()).and_then(|c| c.node.inputs.iter().chain(&c.node.outputs).find(|p| &p.name == name && p.side == *side));
			if let (Some(port), Some(at)) = (port, end(id, *side, name)) {
				let kind = port.type_label.as_deref().filter(|_| port.kind != PortKind::Exec);
				let kind = kind.map(|k| if s.i18n.is_japanese() { crate::node_names::type_ja(k) } else { k });
				let text = kind.map_or(port.label.clone(), |k| format!("{}  {k}", port.label));
				tip(pt, canvas, [at[0] + 12.0, at[1] - 34.0], &text, data_color(pt, Some(port)));
			}
		}
		if let Some(b) = ctrl.marquee_rect() {
			pt.rect(b, 4.0, pt.p.key_primary, 0.12, 0.0);
			pt.rect(b, 4.0, pt.p.key_bright, 0.85, 1.2);
		}
		if let (Some(map), Some(all)) = (ctrl.minimap_rect(canvas), scene.content_bounds()) {
			pt.rect(map, 10.0, pt.p.card, 0.95, 0.0);
			pt.rect(map, 10.0, pt.p.border, 1.0, 1.0);
			let k = ((map.w - 12.0) / all.w).min((map.h - 12.0) / all.h).max(0.0001);
			let put = |x: f32, y: f32, w: f32, h: f32| area(map.x + 6.0 + (x - all.x) * k, map.y + 6.0 + (y - all.y) * k, w * k, h * k);
			pt.with_clip(map, |pt| {
				for c in &cards {
					let size = estimate_node_size(c.node);
					let on = ctrl.is_node_selected(&c.node.id);
					let b = put(c.at.pos[0], c.at.pos[1], size[0], size[1]);
					pt.rect(area(b.x, b.y, b.w.max(2.0), b.h.max(2.0)), 1.0, if on { pt.p.key_bright } else { pt.p.text_secondary }, if on { 1.0 } else { 0.5 }, 0.0);
				}
				pt.rect(put(vp.pan[0], vp.pan[1], canvas.w / z, canvas.h / z), 3.0, pt.p.key_primary, 0.9, 1.2);
			});
		}
	});
}

fn data_color(pt: &Painter<'_>, port: Option<&FlowPort>) -> u32 {
	port.and_then(|p| p.color).unwrap_or(pt.p.key_primary)
}

fn grid(pt: &mut Painter<'_>, canvas: Bounds, vp: &Viewport) {
	let step = 40.0;
	let color = pt.p.text_muted;
	pt.run_clipped(false, |c| {
		let mut x = (vp.pan[0] / step).ceil() * step;
		while (x - vp.pan[0]) * vp.zoom < canvas.w {
			let mut y = (vp.pan[1] / step).ceil() * step;
			while (y - vp.pan[1]) * vp.zoom < canvas.h {
				let p = vp.world_to_screen(canvas, [x, y]);
				c.rect_alpha(area(p[0] - 0.7, p[1] - 0.7, 1.4, 1.4), 0.0, color, 0.26, 0.0);
				y += step;
			}
			x += step;
		}
	});
}

fn card(pt: &mut Painter<'_>, c: &Drawn, z: f32, ink: &Ink, linked: impl Fn(&FlowPort) -> bool) {
	let (n, b, ctrl) = (c.node, c.b, &pt.state.flow_ctrl);
	let selected = ctrl.is_node_selected(&n.id);
	let hovered = ctrl.hovered_node.as_ref() == Some(&n.id);
	let exec = |ports: &[FlowPort]| ports.iter().any(|p| p.kind == PortKind::Exec);
	let start = n.kind == NodeKind::Regular && exec(&n.outputs) && !exec(&n.inputs);
	let away = n.kind == NodeKind::Portal;
	let on: f32 = if n.active { 1.0 } else { 0.5 };
	let r = 12.0 * z.clamp(0.45, 1.1);
	let live = n.live_pulse.max(if n.live_activity { 0.8 } else { 0.0 }).min(1.0);
	if live > 0.02 {
		pt.glow(b, r, 14.0 * z.max(0.5), pt.p.live, 0.2 + 0.3 * live);
	} else {
		pt.glow(b, r, 10.0 * z.max(0.5), 0x000000, if pt.p.is_dark { 0.35 } else { 0.10 });
	}
	pt.rect(b, r, if away { pt.p.bg } else { pt.p.card }, 1.0, 0.0);
	let kind = n.header_color.unwrap_or(pt.p.border);
	let (line, alpha, w) = match () {
		_ if n.warning.is_some() => (pt.p.danger, 0.9, 1.4),
		_ if live > 0.02 => (pt.p.live, 0.95, 1.6),
		_ if selected => (pt.p.text, 0.95, 1.8),
		_ if start => (ink.start, 0.75, 1.2),
		_ if away => (pt.p.border, 1.0, 1.0),
		_ => (mix_rgb(pt.p.border, kind, 0.45), if hovered { 1.0 } else { 0.8 }, if hovered { 1.4 } else { 1.0 }),
	};
	pt.rect(b, r, line, alpha * on.max(0.7), w);
	let ink_text = mix_rgb(pt.p.card, pt.p.text, on);
	let pad = PAD * z;

	if z < LABELS_FROM {
		// 引いて見る時は、名前だけを読める大きさで。入らないほど小さければ、形だけを見せる。
		if b.w >= 40.0 && b.h >= 14.0 {
			let size = (TITLE * z * 1.25).clamp(8.5, 13.0);
			let line_h = size * 1.35;
			let rows = ((b.h - 4.0) / line_h).floor().clamp(1.0, 3.0) as usize;
			let mut lines = pt.wrap(&n.title, size, true, b.w - 10.0, rows);
			// 1、2文字だけの行を残さない。
			if lines.len() > 1 && lines.last().is_some_and(|l| l.chars().count() < 3) {
				let even = pt.wrap(&n.title, size, true, (b.w - 10.0) * 0.74, rows);
				if even.len() == lines.len() && !even.last().is_some_and(|l| l.ends_with('…')) {
					lines = even;
				}
			}
			let mut y = b.y + (b.h - lines.len() as f32 * line_h) * 0.5;
			for text in &lines {
				pt.text_center(area(b.x + 5.0, y, b.w - 10.0, line_h), size, true, ink_text, text);
				y += line_h;
			}
		}
	} else {
		let open = if n.can_open_graph { 20.0 * z } else { 0.0 };
		let (top, h) = if n.subtitle.is_empty() { (3.0, NODE_HEADER_H - 4.0) } else { (6.0, 19.0) };
		pt.text(b.x + pad, b.y + top * z, b.w - pad * 2.0 - open, h * z, TITLE * z, true, ink_text, &n.title);
		if !n.subtitle.is_empty() {
			pt.text(b.x + pad, b.y + 24.0 * z, b.w - pad * 2.0, 16.0 * z, NOTE * z, false, pt.p.text_muted, &n.subtitle);
		}
		if n.can_open_graph {
			// 押せる所は、当たり判定と同じ右上の 16 四方。
			let (x, y) = (b.right() - 14.0 * z, b.y + 14.0 * z);
			let k = 4.0 * z;
			for (x0, y0, x1, y1) in [(x - k, y + k, x + k, y - k), (x - k * 0.4, y - k, x + k, y - k), (x + k, y - k, x + k, y + k * 0.4)] {
				pt.line(x0, y0, x1, y1, 1.5, pt.p.text_secondary, 1.0);
			}
		}
		if let Some((label, color)) = n.chips.first() {
			let chip = area(b.x + pad, b.y + 43.0 * z, (pt.text_w(label, NOTE * z, false) + 12.0 * z).min(b.w - pad * 2.0), 17.0 * z);
			pt.rect(chip, chip.h * 0.5, *color, 0.22, 0.0);
			pt.text(chip.x + 6.0 * z, chip.y, chip.w - 6.0 * z, chip.h, NOTE * z, false, pt.p.text_secondary, label);
		}
		rows(pt, c, z, on);
		if let Some(why) = &n.warning {
			pt.text(b.x + pad, b.bottom() - (NODE_WARN_H + 4.0) * z, b.w - pad * 2.0, NODE_WARN_H * z, NOTE * z, false, pt.p.danger, why);
		}
	}

	for port in n.inputs.iter().chain(&n.outputs) {
		let Some(at) = port_world_pos(&c.at, port.side, &port.name) else { continue };
		let p = [if port.side == PortSide::Input { b.x } else { b.right() }, b.y + (at[1] - c.at.pos[1]) * z];
		let joined = linked(port);
		let hot = ctrl.hovered_port.as_ref().is_some_and(|(id, name, side)| *id == n.id && *name == port.name && *side == port.side);
		// 値を畳んだ口は、触った時だけ見せる。
		if !joined && !hot && !selected && !hovered && port.badge.is_some() || !joined && z < LABELS_FROM {
			continue;
		}
		let color = match port.kind {
			PortKind::Exec if fails(&port.name) => ink.fail,
			PortKind::Exec => ink.flow,
			_ => data_color(pt, Some(port)),
		};
		let radius = (if port.kind == PortKind::Exec { 4.0f32 } else { 3.3 } * z).clamp(2.2, 5.0) * if hot { 1.5 } else { 1.0 };
		if joined {
			pt.circle(p[0], p[1], radius, color, on, 0.0);
		} else {
			pt.circle(p[0], p[1], radius, pt.p.card, 1.0, 0.0);
			pt.circle(p[0], p[1], radius, color, 0.9, 1.3);
		}
	}
	if start {
		pt.draw_star4(b.x, b.y + NODE_HEADER_H * 0.5 * z, 9.0 * z.clamp(0.6, 1.1), ink.start, on);
	}
}

/// 口の名前と、畳んだ値。
fn rows(pt: &mut Painter<'_>, c: &Drawn, z: f32, on: f32) {
	let (n, b) = (c.node, c.b);
	let (pad, size, h) = (PAD * z, LABEL * z, NODE_PORT_ROW_H * z);
	let top = b.y + node_ports_top_offset(n) * z;
	let soft = mix_rgb(pt.p.card, pt.p.text_secondary, on);
	for i in 0..n.inputs.len().max(n.outputs.len()) {
		let y = top + i as f32 * h;
		let mut right = b.right() - pad;
		if let Some(p) = n.outputs.get(i) {
			if let Some(mark) = &p.badge {
				let w = pt.text_w(mark, NOTE * z, false) + 10.0 * z;
				let chip = area(right - w, y + 2.5 * z, w, h - 5.0 * z);
				pt.rect(chip, chip.h * 0.5, pt.p.text_muted, 0.16, 0.0);
				pt.text_center(chip, NOTE * z, false, pt.p.text_secondary, mark);
				right -= w + 5.0 * z;
			}
			let w = pt.text_w(&p.label, size, false).min(b.w * 0.7);
			right -= w;
			pt.text(right, y, w + 1.0, h, size, false, soft, &p.label);
			right -= 14.0 * z;
		}
		let Some(p) = n.inputs.get(i).filter(|p| p.kind != PortKind::Exec) else { continue };
		let room = (right - b.x - pad).max(0.0);
		let value_w = p.badge.as_ref().map_or(0.0, |v| pt.text_w(v, size, false).min(64.0 * z) + 10.0 * z);
		let name = pt.text_w(&p.label, size, false).min((room - value_w).max(0.0));
		pt.text(b.x + pad, y, name + 1.0, h, size, false, soft, &p.label);
		if let Some(value) = &p.badge {
			let left = room - name - 10.0 * z;
			let w = pt.text_w(value, size, false).min(left);
			pt.text(right - w, y, w + 1.0, h, size, false, mix_rgb(pt.p.card, pt.p.text, on), value);
		}
	}
}

fn tip(pt: &mut Painter<'_>, canvas: Bounds, at: [f32; 2], text: &str, color: u32) {
	let w = (pt.text_w(text, 12.5, false) + 22.0).min(360.0);
	let b = area(at[0].min(canvas.right() - w - 8.0).max(canvas.x + 8.0), at[1].max(canvas.y + 8.0), w, 27.0);
	pt.rect(b, 8.0, pt.p.dialog.panel, 1.0, 0.0);
	pt.rect(b, 8.0, color, 0.8, 1.1);
	pt.text(b.x + 11.0, b.y, w - 20.0, b.h, 12.5, false, pt.p.text, text);
}

fn stroke(pt: &mut Painter<'_>, path: &[[f32; 2]], w: f32, color: u32, alpha: f32, dash: bool) {
	// 透かして描くと継ぎ目が数珠になるので、地の色と混ぜて塗る。
	let color = mix_rgb(pt.p.bg, color, alpha);
	pt.run_clipped(false, |c| {
		for (i, s) in path.windows(2).enumerate() {
			if !dash || i % 2 == 0 {
				c.line(s[0][0], s[0][1], s[1][0], s[1][1], w, color, 1.0);
			}
		}
	});
}
