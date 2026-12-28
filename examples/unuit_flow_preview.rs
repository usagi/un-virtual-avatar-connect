//! Real-graph visual preview renderer for `unuit-flow` (Milestone 3A).
//!
//! Loads real `.flowgraph.toml` files (strictly read-only!) using UNVAC's real
//! `FlowgraphDocument::parse` and `registry()`, projects them into `unuit_flow::FlowScene`,
//! renders with UNArtDesign 1.2 + U.N. Connect's Mint Teal accent, and prints frame timings.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use unuit::area;
use unuit::theme::builtin::{DARK, LIGHT};
use unuit_canvas::{FontArc, Fonts, mix_rgb};
use unuit_flow::layout::{LayoutEdge, LayoutGroup, LayoutNode, LayoutOptions, layout_with_groups};
use unuit_flow::software::{FlowPalette, render_flow};
use unuit_flow::{
	EdgeStyle, FlowController, FlowEdge, FlowGroup, FlowNode, FlowPort, FlowScene, NodeKind, PortKind, PortSide,
	estimate_node_size, parse_hex_color,
};
use virtual_avatar_connect::flowgraph::document::FlowgraphDocument;
use virtual_avatar_connect::flowgraph::loader::reference::parse_port_ref;
use virtual_avatar_connect::flowgraph::registry::registry;
use virtual_avatar_connect::flowgraph::socket::SocketType;

struct FontSet {
	regular: Fonts,
	bold: Fonts,
}

fn load_fonts() -> FontSet {
	let load_path = |p: &Path| -> Option<FontArc> {
		let bytes = std::fs::read(p).ok()?;
		FontArc::try_from_vec(bytes).ok()
	};
	#[cfg(windows)]
	{
		let windir = PathBuf::from(std::env::var_os("WINDIR").expect("WINDIR")).join("Fonts");
		let reg_latin = ["segoeui.ttf", "arial.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let bold_latin = ["segoeuib.ttf", "arialbd.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let reg_ja = ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let bold_ja = ["YuGothB.ttc", "meiryob.ttc", "meiryo.ttc", "YuGothM.ttc"].into_iter().find_map(|f| load_path(&windir.join(f)));

		let mut regular = match reg_latin.clone() {
			Some(f) => Fonts::new(f),
			None => Fonts::system().expect("system font"),
		};
		if let Some(ja) = reg_ja.clone() {
			regular.add_fallback(ja);
		}
		regular.tabular_digits(true);

		let mut bold = match bold_latin.or(reg_latin) {
			Some(f) => Fonts::new(f),
			None => Fonts::system().expect("system bold font"),
		};
		if let Some(ja) = bold_ja.or(reg_ja) {
			bold.add_fallback(ja);
		}
		bold.tabular_digits(true);
		return FontSet { regular, bold };
	}
	#[cfg(not(windows))]
	{
		FontSet {
			regular: Fonts::system().expect("system font"),
			bold: Fonts::system().expect("system bold font"),
		}
	}
}

fn port_kind_of(ty: &SocketType, is_exec: bool) -> PortKind {
	if is_exec {
		PortKind::Exec
	} else if matches!(ty, SocketType::Table) {
		PortKind::Table
	} else if matches!(ty, SocketType::Quantity) {
		PortKind::Quantity
	} else {
		PortKind::Data
	}
}

fn short_feature(feature: &str) -> &str {
	feature.rsplit('.').next().unwrap_or(feature)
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

fn property_preview(props: &toml::Table) -> Option<String> {
	for key in ["value", "persona_id", "channels"] {
		if let Some(val) = props.get(key) {
			let formatted = match val {
				toml::Value::String(s) => format!("= \"{s}\""),
				toml::Value::Integer(i) => format!("= {i}"),
				toml::Value::Float(f) => format!("= {f}"),
				toml::Value::Boolean(b) => format!("= {b}"),
				toml::Value::Array(arr) => {
					let parts: Vec<String> = arr.iter().take(2).map(|v| v.to_string()).collect();
					format!("= [{}]", parts.join(", "))
				}
				other => format!("= {other}"),
			};
			return Some(truncate_chars(&formatted, 26));
		}
	}
	None
}

fn parse_module_ports(path: &Path) -> Option<(Vec<FlowPort>, Vec<FlowPort>)> {
	let raw = std::fs::read_to_string(path).ok()?;
	let doc = FlowgraphDocument::parse(&raw, Some(path)).ok()?;
	let inputs = doc
		.parsed
		.graph
		.inputs
		.iter()
		.map(|p| {
			let kind = if p.ty == "exec" { PortKind::Exec } else { PortKind::Data };
			FlowPort::new(&p.name, &p.name, PortSide::Input, kind)
		})
		.collect();
	let outputs = doc
		.parsed
		.graph
		.outputs
		.iter()
		.map(|p| {
			let kind = if p.ty == "exec" { PortKind::Exec } else { PortKind::Data };
			FlowPort::new(&p.name, &p.name, PortSide::Output, kind)
		})
		.collect();
	Some((inputs, outputs))
}

fn build_scene(path: &Path, profile_root: Option<&Path>, force_layout: bool) -> FlowScene {
	let raw = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
	let doc = FlowgraphDocument::parse(&raw, Some(path)).expect("parse flowgraph");
	let reg = registry();

	let mut nodes = Vec::new();
	let mut port_kinds: HashMap<(String, String, PortSide), PortKind> = HashMap::new();

	for n in &doc.parsed.nodes {
		let spec = reg.spec(&n.feature);
		let pos = n.position.map(|[x, y]| [x as f32, y as f32]).unwrap_or([0.0, 0.0]);
		let title = spec
			.as_ref()
			.map(|s| s.title.clone())
			.unwrap_or_else(|| n.feature.clone());
		let mut fn_ = FlowNode::new(&n.id, title, short_feature(&n.feature), pos);
		if let Some(ec) = reg.effect_class(&n.feature) {
			let col = match ec {
				"pure" => 0x8dd9cd,
				"stateful" => 0xc5acff,
				"effectful" => 0xffb34d,
				_ => 0x9aa4b8,
			};
			fn_.chips.push((ec.to_string(), col));
		}
		fn_.can_trigger = reg.is_control_triggerable(&n.feature);
		fn_.body_preview = property_preview(&n.properties);
		if let Some(s) = spec {
			for p in &s.inputs {
				if p.name.starts_with("__") && p.name.ends_with("__") {
					continue;
				}
				let kind = port_kind_of(&p.ty, p.is_exec);
				port_kinds.insert((n.id.clone(), p.name.clone(), PortSide::Input), kind);
				fn_.inputs.push(FlowPort::new(&p.name, &p.label, PortSide::Input, kind));
			}
			for p in &s.outputs {
				if p.name.starts_with("__") && p.name.ends_with("__") {
					continue;
				}
				let kind = port_kind_of(&p.ty, p.is_exec);
				port_kinds.insert((n.id.clone(), p.name.clone(), PortSide::Output), kind);
				fn_.outputs.push(FlowPort::new(&p.name, &p.label, PortSide::Output, kind));
			}
		} else {
			fn_.warning = Some("unknown feature".into());
		}
		nodes.push(fn_);
	}

	// Include module instances with their real declared [graph.inputs]/[graph.outputs].
	for inst in &doc.parsed.instances {
		let pos = inst.position.map(|[x, y]| [x as f32, y as f32]).unwrap_or([0.0, 0.0]);
		let mut fn_ = FlowNode::new(&inst.id, format!("{} · {}", inst.id, inst.graph), "graph.instance", pos);
		fn_.kind = NodeKind::ModuleInstance;
		fn_.can_open_graph = true;
		fn_.deletable = false;
		fn_.chips.push(("module".into(), 0xc5acff));
		if let Some(root) = profile_root {
			let mod_path = root.join(format!("{}.flowgraph.toml", inst.graph));
			if let Some((ins, outs)) = parse_module_ports(&mod_path) {
				for p in &ins {
					port_kinds.insert((inst.id.clone(), p.name.clone(), PortSide::Input), p.kind);
				}
				for p in &outs {
					port_kinds.insert((inst.id.clone(), p.name.clone(), PortSide::Output), p.kind);
				}
				fn_.inputs = ins;
				fn_.outputs = outs;
			}
		}
		nodes.push(fn_);
	}

	// Apply group-aware auto-layout for nodes that had no explicit position.
	let missing_any = doc.parsed.nodes.iter().any(|n| n.position.is_none());
	let groups: Vec<FlowGroup> = doc
		.parsed
		.groups
		.iter()
		.map(|g| FlowGroup {
			id: g.id.clone(),
			label: g.label.clone().unwrap_or_else(|| g.id.clone()),
			node_ids: g.node_ids.clone(),
			color: g.color.as_deref().and_then(parse_hex_color),
		})
		.collect();

	let mut edges = Vec::new();
	for (i, e) in doc.parsed.edges.iter().enumerate() {
		let (Ok(fr), Ok(tr)) = (parse_port_ref(&e.from), parse_port_ref(&e.to)) else {
			continue;
		};
		let is_portal = fr.fq_path.is_some() || tr.fq_path.is_some();
		let kind = port_kinds
			.get(&(fr.node_id.clone(), fr.port.clone(), PortSide::Output))
			.copied()
			.unwrap_or(PortKind::Data);
		let style = if is_portal {
			EdgeStyle::Portal
		} else if kind == PortKind::Exec {
			EdgeStyle::Exec
		} else {
			EdgeStyle::Data
		};
		edges.push(FlowEdge {
			id: format!("e-{i}"),
			from_node: fr.node_id,
			from_port: fr.port,
			to_node: tr.node_id,
			to_port: tr.port,
			style,
			animated: style == EdgeStyle::Exec,
			label: None,
		});
	}

	if missing_any || force_layout {
		let lnodes: Vec<LayoutNode> = nodes
			.iter()
			.map(|n| {
				let sz = estimate_node_size(n);
				LayoutNode { id: n.id.clone(), width: sz[0], height: sz[1] }
			})
			.collect();
		let ledges: Vec<LayoutEdge> = edges
			.iter()
			.map(|e| LayoutEdge { from: e.from_node.clone(), to: e.to_node.clone() })
			.collect();
		let lgroups: Vec<LayoutGroup> = groups
			.iter()
			.map(|g| LayoutGroup { id: g.id.clone(), node_ids: g.node_ids.clone() })
			.collect();
		let placed = layout_with_groups(&lnodes, &ledges, &lgroups, LayoutOptions::default());
		for n in &mut nodes {
			if let Some(&p) = placed.get(&n.id) {
				n.pos = p;
			}
		}
	}

	FlowScene { nodes, edges, groups }
}

fn palette_annular() -> FlowPalette {
	FlowPalette::from_theme(true, DARK.surface, 0x151e2c, 0x2f435a, DARK.text, DARK.boundary, 0x8dd9cd, 0x2fd4bf)
}

fn palette_midnight() -> FlowPalette {
	FlowPalette::from_theme(false, LIGHT.surface, 0xffffff, 0xcabaa0, LIGHT.text, 0x5c5368, 0x17675d, 0x0f766e)
}

fn palette_lunar() -> FlowPalette {
	FlowPalette::from_theme(
		true,
		DARK.surface,
		0x281e3b,
		0x4d3c68,
		DARK.text,
		DARK.boundary,
		mix_rgb(0x8dd9cd, 0xb6e8df, 0.2),
		0x5eead4,
	)
}

fn save_png(path: &Path, pixels: &[u32], w: usize, h: usize) {
	if let Some(p) = path.parent() {
		std::fs::create_dir_all(p).expect("mkdir");
	}
	let mut img = image::RgbImage::new(w as u32, h as u32);
	for y in 0..h {
		for x in 0..w {
			let px = pixels[y * w + x];
			img.put_pixel(x as u32, y as u32, image::Rgb([((px >> 16) & 255) as u8, ((px >> 8) & 255) as u8, (px & 255) as u8]));
		}
	}
	img.save(path).expect("save png");
}

fn render_shot(
	out_dir: &Path,
	name: &str,
	scene: &FlowScene,
	pal: &FlowPalette,
	fonts: &mut FontSet,
	zoom_detail: bool,
) {
	let w = 1360usize;
	let h = 800usize;
	let rect = area(0.0, 0.0, w as f32, h as f32);
	let mut ctrl = FlowController::new();
	ctrl.fit_scene(rect, scene);
	if zoom_detail {
		// Focus on a dense cluster near the middle of the graph to showcase nodes, ports, chips, and wires.
		let mut ys: Vec<f32> = scene.nodes.iter().map(|n| n.pos[1]).collect();
		ys.sort_by(f32::total_cmp);
		let mid_y = ys.get(ys.len() / 2).copied().unwrap_or(0.0);
		let mut xs: Vec<f32> = scene.nodes.iter().map(|n| n.pos[0]).collect();
		xs.sort_by(f32::total_cmp);
		let mid_x = xs.get(xs.len() / 3).copied().unwrap_or(0.0);
		ctrl.viewport.zoom = 0.80;
		ctrl.viewport.pan = [mid_x - 140.0, mid_y - 260.0];
	}
	if let Some(n) = scene.nodes.first() {
		ctrl.select_nodes([n.id.clone()]);
	}
	let mut pixels = vec![0u32; w * h];
	let start = Instant::now();
	render_flow(&mut pixels, w, 1.0, &mut fonts.regular, &mut fonts.bold, rect, scene, &ctrl, pal);
	let ms = start.elapsed().as_secs_f64() * 1000.0;
	let out = out_dir.join(name);
	save_png(&out, &pixels, w, h);
	println!(
		"Saved {name:<36} ({:>2} nodes, {:>3} edges, {} groups, zoom={:.2}) in {ms:.2} ms",
		scene.nodes.len(),
		scene.edges.len(),
		scene.groups.len(),
		ctrl.viewport.zoom,
	);
}

fn main() {
	let out_dir = std::env::args()
		.nth(1)
		.map(PathBuf::from)
		.unwrap_or_else(|| PathBuf::from("target/review/unuit-flow-preview"));
	let mut fonts = load_fonts();

	let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
	let twitch = build_scene(&repo.join("flowgraph.local/twitch-to-tts/main.flowgraph.toml"), None, false);
	let twitch_auto = build_scene(&repo.join("flowgraph.local/twitch-to-tts/main.flowgraph.toml"), None, true);
	render_shot(&out_dir, "twitch-to-tts-annular.png", &twitch_auto, &palette_annular(), &mut fonts, false);
	render_shot(&out_dir, "twitch-to-tts-midnight.png", &twitch_auto, &palette_midnight(), &mut fonts, false);
	let _ = twitch;

	let prod_root = std::env::var_os("APPDATA")
		.map(PathBuf::from)
		.map(|p| p.join("UN Virtual Avatar Connect/profiles/un-virtual-avatar-connect/flowgraph.local"))
		.filter(|p| p.is_dir());

	if let Some(root) = prod_root.as_deref() {
		let cp = root.join("stream/channel-points.flowgraph.toml");
		if cp.is_file() {
			let scene = build_scene(&cp, Some(root), false);
			render_shot(&out_dir, "prod-channel-points-lunar.png", &scene, &palette_lunar(), &mut fonts, false);
		}
		let ao = root.join("conversation/assistant-output.flowgraph.toml");
		if ao.is_file() {
			let scene = build_scene(&ao, Some(root), false);
			render_shot(&out_dir, "prod-assistant-output-annular.png", &scene, &palette_annular(), &mut fonts, false);
		}
		let en = root.join("stream/event-notices.flowgraph.toml");
		if en.is_file() {
			let scene = build_scene(&en, Some(root), false);
			render_shot(&out_dir, "prod-event-notices-fit-lunar.png", &scene, &palette_lunar(), &mut fonts, false);
			render_shot(&out_dir, "prod-event-notices-zoom-lunar.png", &scene, &palette_lunar(), &mut fonts, true);
		}
	} else {
		let fallback = repo.join("flowgraph.example/lambda-demo/main.flowgraph.toml");
		let scene = build_scene(&fallback, Some(&repo.join("flowgraph.example")), false);
		render_shot(&out_dir, "lambda-demo-lunar.png", &scene, &palette_lunar(), &mut fonts, false);
	}
}
