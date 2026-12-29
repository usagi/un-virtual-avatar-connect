#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod flowgraph;
mod history;
mod i18n;
mod icons;
mod mic;
mod node_names;
mod prep;
mod recap;
mod recipes;
mod records;
mod score;
mod setup;
mod stage;
mod state;
mod portraits;
mod theme;
mod tray;
mod ui;
mod unpm_guard;
mod view;
mod wiring;
mod words;

use backend::{AppEvent, Backend, spawn_backend};
use prep::{Pick, PrepAct};
use state::{Action, AppState, ClipOp, Tab};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::ThemePreference;
use tray::TrayController;
use ui::FontSet;
use unuit::Bounds;
use unuit_ui::controls::{self, Act, Controls, Edit, STANDARD, Target, Typing};
use unuit_ui::software::{FontArc, Fonts};
use unuit_ui::{Clipboard, Field, Key as FieldKey, Motion as FieldMotion, SystemClipboard, Transfer};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Icon as WindowIcon, Theme as WinitTheme, Window, WindowId};

fn load_font_set() -> Result<FontSet, String> {
	let load_path = |p: &Path| -> Option<FontArc> {
		let bytes = std::fs::read(p).ok()?;
		FontArc::try_from_vec(bytes).ok()
	};

	#[cfg(windows)]
	{
		let windir = PathBuf::from(std::env::var_os("WINDIR").ok_or("missing WINDIR")?).join("Fonts");
		let reg_latin = ["segoeui.ttf", "arial.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let bold_latin = ["segoeuib.ttf", "arialbd.ttf"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let reg_ja = ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"].into_iter().find_map(|f| load_path(&windir.join(f)));
		let bold_ja = ["YuGothB.ttc", "meiryob.ttc", "meiryo.ttc", "YuGothM.ttc"].into_iter().find_map(|f| load_path(&windir.join(f)));

		let mut regular = match reg_latin.clone() {
			Some(f) => Fonts::new(f),
			None => Fonts::system().map_err(|e| format!("load system fonts: {e}"))?,
		};
		let has_japanese = if let Some(ja) = reg_ja.clone() {
			regular.add_fallback(ja);
			true
		} else {
			regular.ensure_japanese().is_ok()
		};
		regular.tabular_digits(true);

		let mut bold = match bold_latin.or(reg_latin) {
			Some(f) => Fonts::new(f),
			None => Fonts::system().map_err(|e| format!("load bold fonts: {e}"))?,
		};
		if let Some(ja) = bold_ja.or(reg_ja) {
			bold.add_fallback(ja);
		} else {
			let _ = bold.ensure_japanese();
		}
		bold.tabular_digits(true);

		let mut display = match load_path(&windir.join("yumindb.ttf")).or_else(|| load_path(&windir.join("BIZ-UDMinchoM.ttc"))) {
			Some(f) => Fonts::new(f),
			None => match load_path(&windir.join("segoeuib.ttf")) {
				Some(f) => Fonts::new(f),
				None => Fonts::system().map_err(|e| format!("load heading fonts: {e}"))?,
			},
		};
		let _ = display.ensure_japanese();
		return Ok(FontSet { regular, bold, display, backdrop: Default::default(), has_japanese });
	}

	#[cfg(not(windows))]
	{
		let mut regular = Fonts::system().map_err(|e| format!("load system fonts: {e}"))?;
		let has_japanese = regular.missing("あ日本語").is_none();
		regular.tabular_digits(true);
		let mut bold = Fonts::system().map_err(|e| format!("load bold fonts: {e}"))?;
		bold.tabular_digits(true);
		let display = Fonts::system().map_err(|e| format!("load heading fonts: {e}"))?;
		Ok(FontSet { regular, bold, display, backdrop: Default::default(), has_japanese })
	}
}

fn save_rgb_png(path: &Path, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
	}
	let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
	let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
	encoder.set_color(png::ColorType::Rgb);
	encoder.set_depth(png::BitDepth::Eight);
	let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
	let mut rgb = Vec::with_capacity(width * height * 3);
	for &px in pixels {
		rgb.push(((px >> 16) & 255) as u8);
		rgb.push(((px >> 8) & 255) as u8);
		rgb.push((px & 255) as u8);
	}
	writer.write_image_data(&rgb).map_err(|e| format!("png data: {e}"))?;
	Ok(())
}

fn render_preview_screenshots(out_dir: &Path) -> Result<(), String> {
	std::fs::create_dir_all(out_dir).map_err(|e| format!("mkdir {}: {e}", out_dir.display()))?;
	let mut fonts = load_font_set()?;
	let w = 1360usize;
	let h = 820usize;
	let mut buf = vec![0u32; w * h];

	// 1-3: Control (Live) across all 3 themes
	for (name, theme) in [
		("home-annular-ja.png", ThemePreference::AnnularEclipse),
		("home-midnight-ja.png", ThemePreference::MidnightSun),
		("home-lunar-ja.png", ThemePreference::LunarEclipse),
	] {
		let mut state = AppState::preview_sample(Tab::Control, theme, "ja-JP");
		state.settings.stage_symbols = true;
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join(name);
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 配信のほかの状態: 読み上げの故障、停止中、初めて、狭い画面
	for (name, kind) in [("live-fault-ja.png", 0), ("live-stopped-ja.png", 1), ("live-empty-ja.png", 2), ("live-first-ja.png", 3)] {
		let mut state = AppState::preview_sample(Tab::Control, ThemePreference::AnnularEclipse, "ja-JP");
		state.show_sample_case(kind);
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join(name);
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 4: Studio Fit View (real 52n/74e/6g graph)
	{
		let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::LunarEclipse, "ja-JP");
		let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		if let Some(rect) = out.canvas_rect {
			state.flow_ctrl.fit_scene(rect, &state.flow_scene);
		}
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("studio-fit-lunar-ja.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 5: Studio Live Pulse Zoom 0.90x (shows glowing pulse wave, hovered pin tooltip, LF-2 caps, Test Trigger & inline props)
	{
		let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::LunarEclipse, "ja-JP");
		state.rebuild_flow_scene(true);
		state.flow_ctrl.anim_phase = 0.62;
		if let Some(first_id) = state.flow_scene.nodes.first().map(|n| n.id.clone()) {
			state.ignite_pulse_from(&first_id);
			state.rebuild_flow_scene(true);
		}
		let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		if let Some(rect) = out.canvas_rect {
			if let Some(target) = state.flow_scene.nodes.iter().find(|n| !n.inputs.is_empty() && !n.outputs.is_empty()) {
				state.flow_ctrl.select_nodes([target.id.clone()]);
				if let Some(out_p) = target.outputs.first() {
					state.flow_ctrl.hovered_port = Some((target.id.clone(), out_p.name.clone(), unuit_flow::PortSide::Output));
				}
				state.flow_ctrl.viewport.zoom = 0.90;
				state.flow_ctrl.viewport.pan = [target.pos[0] - rect.w * 0.25 / 0.90, target.pos[1] - rect.h * 0.28 / 0.90];
			} else {
				state.flow_ctrl.fit_scene(rect, &state.flow_scene);
			}
		}
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("studio-live-pulse-lunar.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 6: Studio Auto-Layout with live execution pulse wave (zero overlapping groups/nodes!)
	{
		let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::LunarEclipse, "ja-JP");
		state.rebuild_flow_scene(true);
		state.flow_ctrl.anim_phase = 0.44;
		if let Some(first_id) = state.flow_scene.nodes.first().map(|n| n.id.clone()) {
			state.ignite_pulse_from(&first_id);
			state.rebuild_flow_scene(true);
		}
		let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		if let Some(rect) = out.canvas_rect {
			state.flow_ctrl.fit_scene(rect, &state.flow_scene);
		}
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("studio-autolayout-lunar.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 7: Studio Pin-Drop Compatible Quick-Add Palette (Annular Eclipse)
	{
		let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::AnnularEclipse, "ja-JP");
		state.rebuild_flow_scene(true);
		let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		if let Some(rect) = out.canvas_rect {
			state.flow_ctrl.fit_scene(rect, &state.flow_scene);
		}
		state.open_quick_add_for_pin(state::PinDropContext {
			from_node: "eventsub".into(),
			from_port: "payload".into(),
			from_side: unuit_flow::PortSide::Output,
			from_type: "json".into(),
			drop_world: [600.0, 260.0],
		});
		state.quick_add_selected = 1;
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("studio-pindrop-annular.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 8: Studio Midnight Sun with Rounded Orthogonal Wire Routing
	{
		let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::MidnightSun, "ja-JP");
		state.rebuild_flow_scene(true);
		state.flow_ctrl.wire_routing = unuit_flow::WireRouting::Orthogonal;
		let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		if let Some(rect) = out.canvas_rect {
			state.flow_ctrl.fit_scene(rect, &state.flow_scene);
		}
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("studio-orthogonal-midnight.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// 11: Global Ctrl+K Command Palette (Annular Eclipse, JA)
	{
		let mut state = AppState::preview_sample(Tab::Control, ThemePreference::AnnularEclipse, "ja-JP");
		state.open_cmd_palette();
		state.cmd_palette_field = state::new_field("試運転");
		state.cmd_palette_selected = 0;
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join("cmd-palette-annular-ja.png");
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}

	// つなぐ相手・できること・設定。暗い時、明るい時、英語で狭い時。
	use state::{Can, Partner, Pref};
	use ThemePreference::{AnnularEclipse as Annular, LunarEclipse as Lunar, MidnightSun as Sun};
	let recipe = |id: &str| recipes::RECIPES.iter().position(|r| r.id == id).map(Can::Recipe);
	type Setup = Box<dyn Fn(&mut AppState)>;
	let shots: Vec<(&str, Tab, ThemePreference, &str, Setup)> = vec![
		("connect-legacy.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| {
			s.partner = Some(Partner::Motion);
			s.api.local_motion = Some(false);
			s.profile_dir = Some(PathBuf::from("preview"));
		})),
		("connect-motion.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.partner = Some(Partner::Motion))),
		("connect-avatar.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.partner = Some(Partner::Avatar))),
		("connect-vet.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.partner = Some(Partner::Vet))),
		("connect-twitch.png", Tab::Connect, Lunar, "ja-JP", Box::new(|s| s.partner = Some(Partner::Twitch))),
		("connect-obs-own.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| {
			s.show_sample_case(17);
			s.tab_scroll[AppState::tab_index(Tab::Connect)] = 1500.0;
		})),
		("connect-obs-lines.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| {
			s.show_sample_case(18);
			s.tab_scroll[AppState::tab_index(Tab::Connect)] = 860.0;
		})),
		("connect-obs-lines-light.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| {
			s.show_sample_case(18);
			s.tab_scroll[AppState::tab_index(Tab::Connect)] = 1500.0;
		})),
		("connect-obs-lines-en-narrow.png", Tab::Connect, Annular, "en-US", Box::new(|s| {
			s.show_sample_case(18);
			s.tab_scroll[AppState::tab_index(Tab::Connect)] = 1000.0;
		})),
		("connect-twitch-other.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(16))),
		("connect-obs-size.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(15))),
		("connect-twitch-signin.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(4))),
		("connect-ai.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.partner = Some(Partner::Ai))),
		("connect-ai-unsaved.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| s.show_sample_case(5))),
		("connect-speech.png", Tab::Connect, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(6))),
		("connect-mic.png", Tab::Connect, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(8))),
		("connect-mic-first.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| s.show_sample_case(9))),
		("connect-words.png", Tab::Connect, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(7))),
		("connect-obs.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| s.show_sample_case(11))),
		("connect-obs-lower.png", Tab::Connect, Lunar, "ja-JP", Box::new(|s| {
			s.show_sample_case(11);
			s.tab_scroll[AppState::tab_index(Tab::Connect)] = 560.0;
		})),
		("connect-obs-en-narrow.png", Tab::Connect, Annular, "en-US", Box::new(|s| s.show_sample_case(11))),
		("connect-offline.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(1))),
		("prep.png", Tab::Prepare, Annular, "ja-JP", Box::new(|s| s.show_sample_case(12))),
		("prep-lower.png", Tab::Prepare, Lunar, "ja-JP", Box::new(|s| {
			s.show_sample_case(12);
			s.tab_scroll[AppState::tab_index(Tab::Prepare)] = 720.0;
		})),
		("prep-light.png", Tab::Prepare, Sun, "ja-JP", Box::new(|s| s.show_sample_case(12))),
		("prep-rewards.png", Tab::Prepare, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(13))),
		("prep-en-narrow.png", Tab::Prepare, Annular, "en-US", Box::new(|s| s.show_sample_case(12))),
		("recap.png", Tab::Recap, Annular, "ja-JP", Box::new(|s| s.show_sample_case(14))),
		("recap-lower.png", Tab::Recap, Lunar, "ja-JP", Box::new(|s| {
			s.show_sample_case(14);
			s.tab_scroll[AppState::tab_index(Tab::Recap)] = 520.0;
		})),
		("recap-end.png", Tab::Recap, Sun, "ja-JP", Box::new(|s| {
			s.show_sample_case(14);
			s.recap.asking = true;
			s.tab_scroll[AppState::tab_index(Tab::Recap)] = 1010.0;
		})),
		("recap-en-narrow.png", Tab::Recap, Annular, "en-US", Box::new(|s| s.show_sample_case(14))),
		("recap-empty.png", Tab::Recap, Lunar, "ja-JP", Box::new(|s| s.recap.shelf = Some(recap::Shelf { on: true, ..recap::Shelf::default() }))),
		("home-plan.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.show_sample_case(19))),
		("home-plan-light.png", Tab::Control, Sun, "ja-JP", Box::new(|s| s.show_sample_case(19))),
		("home-plan-en-narrow.png", Tab::Control, Lunar, "en-US", Box::new(|s| s.show_sample_case(19))),
		("home-after.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.show_sample_case(20))),
		("home-before.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.show_sample_case(21))),
		("close-ask.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.show_sample_case(22))),
		("home-recording.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.api.recording = true)),
		("can-flow.png", Tab::Features, Lunar, "ja-JP", Box::new(|s| s.can = s.flow_infos.iter().position(|f| f.reward_node.is_some()).map(Can::Flow))),
		("can-reward.png", Tab::Features, Annular, "ja-JP", Box::new(move |s| s.can = recipe("channel-point-avatar"))),
		("can-chat-light.png", Tab::Features, Sun, "ja-JP", Box::new(move |s| s.can = recipe("chat-echo"))),
		("pref-look.png", Tab::System, Annular, "ja-JP", Box::new(|s| s.pref = Pref::Look)),
		("pref-look-light.png", Tab::System, Sun, "ja-JP", Box::new(|s| s.pref = Pref::Look)),
		("pref-start.png", Tab::System, Lunar, "ja-JP", Box::new(|s| s.pref = Pref::Start)),
		("pref-profiles.png", Tab::System, Lunar, "ja-JP", Box::new(|s| s.pref = Pref::Profiles)),
		("pref-history.png", Tab::System, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(10))),
		("pref-records.png", Tab::System, Annular, "ja-JP", Box::new(|s| s.pref = Pref::Records)),
		("home-fix-reading.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.show_sample_case(23))),
		("home-fix-light.png", Tab::Control, Sun, "ja-JP", Box::new(|s| s.show_sample_case(23))),
		("words-before.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(24))),
		("wiring-new.png", Tab::Flowgraph, Annular, "ja-JP", Box::new(|s| s.show_sample_case(25))),
		("wiring-copy.png", Tab::Flowgraph, Annular, "ja-JP", Box::new(|s| s.show_sample_case(26))),
		("find-wiring.png", Tab::Flowgraph, Annular, "ja-JP", Box::new(|s| s.show_sample_case(33))),
		("find-log.png", Tab::System, Annular, "ja-JP", Box::new(|s| s.show_sample_case(34))),
		("import-done.png", Tab::System, Annular, "ja-JP", Box::new(|s| s.show_sample_case(30))),
		("import-oldest.png", Tab::System, Lunar, "ja-JP", Box::new(|s| s.show_sample_case(31))),
		("import-failed.png", Tab::System, Sun, "ja-JP", Box::new(|s| s.show_sample_case(32))),
		("import-done-en.png", Tab::System, Annular, "en-US", Box::new(|s| s.show_sample_case(31))),
		("connect-ai-own.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(28))),
		("connect-ai-own-failed.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| s.show_sample_case(29))),
		("connect-ai-plan-login.png", Tab::Connect, Sun, "ja-JP", Box::new(|s| s.show_sample_case(35))),
		("connect-ai-plan.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(36))),
		("connect-ai-plan-limit.png", Tab::Connect, Annular, "ja-JP", Box::new(|s| s.show_sample_case(37))),
		("connect-ai-plan-en.png", Tab::Connect, Lunar, "en-US", Box::new(|s| s.show_sample_case(37))),
		("connect-ai-own-en.png", Tab::Connect, Lunar, "en-US", Box::new(|s| s.show_sample_case(28))),
		("wiring-outside.png", Tab::Flowgraph, Annular, "ja-JP", Box::new(|s| s.show_sample_case(27))),
		("ask-update.png", Tab::Control, Annular, "ja-JP", Box::new(|s| s.ask = Some(state::Ask::Update))),
		("wiring-remove.png", Tab::Flowgraph, Sun, "ja-JP", Box::new(|s| s.ask = Some(state::Ask::Remove))),
		("pref-about.png", Tab::System, Sun, "ja-JP", Box::new(|s| s.pref = Pref::About)),
		("wiring-list.png", Tab::Flowgraph, Annular, "ja-JP", Box::new(|s| s.flow_list_open = true)),
		("home-en-narrow.png", Tab::Control, Lunar, "en-US", Box::new(|_| {})),
		("connect-ai-en-narrow.png", Tab::Connect, Lunar, "en-US", Box::new(|s| s.partner = Some(Partner::Ai))),
		("can-en-narrow.png", Tab::Features, Sun, "en-US", Box::new(|_| {})),
	];
	for (name, tab, theme, locale, setup) in shots {
		let (w, h) = if name.contains("narrow") { (1024, 700) } else { (w, h) };
		let mut buf = vec![0u32; w * h];
		let mut state = AppState::preview_sample(tab, theme, locale);
		setup(&mut state);
		ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
		let path = out_dir.join(name);
		save_rgb_png(&path, &buf, w, h)?;
		println!("Saved {}", path.display());
	}
	Ok(())
}

fn render_catalog_screenshot(out_file: &Path) -> Result<(), String> {
	let mut fonts = load_font_set()?;
	let w = 1360usize;
	let h = 820usize;
	let mut buf = vec![0u32; w * h];
	let mut state = AppState::preview_sample(Tab::Flowgraph, ThemePreference::LunarEclipse, "ja-JP");
	state.catalog_mode = true;
	state.rebuild_flow_scene(true);
	state.flow_ctrl.anim_phase = 0.44;
	if let Some(first_id) = state.flow_scene.nodes.first().map(|n| n.id.clone()) {
		state.ignite_pulse_from(&first_id);
		state.rebuild_flow_scene(true);
	}
	let out = ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
	if let Some(rect) = out.canvas_rect {
		state.flow_ctrl.fit_scene(rect, &state.flow_scene);
	}
	ui::render(&mut buf, w, h, 1.0, &mut fonts, &state);
	save_rgb_png(out_file, &buf, w, h)?;
	println!("Saved catalog screenshot {}", out_file.display());
	Ok(())
}

struct ShellApp {
	stage: std::sync::mpsc::Sender<bool>,
	watching: bool,
	window: Option<Arc<Window>>,
	surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
	fonts: FontSet,
	state: AppState,
	backend: Backend,
	clipboard: SystemClipboard,
	tray: TrayController,
	hits: Vec<(Action, Bounds)>,
	stops: Vec<(Action, Bounds)>,
	list_rect: Option<Bounds>,
	detail_rect: Option<Bounds>,
	list_max: f32,
	max_scroll: f32,
	cursor: (f32, f32),
	scale: f32,
	mods: ModifiersState,
	last_dark: Option<bool>,
	next_frame: Option<Instant>,
}

impl ShellApp {
	fn hit_test(&self, x: f32, y: f32) -> Option<Action> {
		self.hits.iter().rev().find(|(_, b)| b.contains(x, y)).map(|(a, _)| *a)
	}

	/// Tab で次の操作へ。出来事は数が多いので左右キーで選ぶ。
	fn move_focus(&mut self, back: bool) {
		let mut order: Vec<Action> = Vec::new();
		for (action, _) in &self.stops {
			if !matches!(action, Action::SelectChain(_)) && !order.contains(action) {
				order.push(*action);
			}
		}
		if order.is_empty() {
			return;
		}
		let at = self.state.focused.and_then(|f| order.iter().position(|a| *a == f));
		let next = match (at, back) {
			(Some(i), false) => (i + 1) % order.len(),
			(Some(i), true) => (i + order.len() - 1) % order.len(),
			(None, false) => 0,
			(None, true) => order.len() - 1,
		};
		self.state.focused = Some(order[next]);
		self.reveal_focus();
	}

	/// 一覧の上下移動。右の中身も一緒に変わる。
	fn move_row(&mut self, step: isize) {
		let row = |action: &Action| match self.state.tab {
			Tab::Connect => matches!(action, Action::SelectPartner(_)),
			Tab::Features => matches!(action, Action::SelectCan(_)),
			Tab::Prepare => matches!(action, Action::Prep(PrepAct::Open(_))),
			Tab::System => matches!(action, Action::SelectPref(_)),
			Tab::Control => matches!(action, Action::Prep(PrepAct::Choose(_))),
			_ => false,
		};
		let rows: Vec<Action> = self.stops.iter().map(|(a, _)| *a).filter(row).collect();
		let now = match self.state.tab {
			Tab::Connect => Some(Action::SelectPartner(self.state.current_partner())),
			Tab::Features => self.state.current_can().map(Action::SelectCan),
			Tab::Prepare => Some(Action::Prep(PrepAct::Open(self.state.prep.at().map_or(self.state.prep.pick, Pick::Item)))),
			Tab::Control => self.state.prep.at().map(|i| Action::Prep(PrepAct::Choose(i))),
			_ => Some(Action::SelectPref(self.state.pref)),
		};
		let Some(at) = now.and_then(|now| rows.iter().position(|a| *a == now)) else { return };
		let next = rows[at.saturating_add_signed(step).min(rows.len() - 1)];
		self.state.apply(next);
		self.state.focused = Some(next);
		self.reveal_focus();
	}

	/// 選んだ項目が隠れていれば、見える所まで送る。
	fn reveal_focus(&mut self) {
		let Some(focused) = self.state.focused else { return };
		let Some((_, b)) = self.stops.iter().rev().find(|(a, _)| *a == focused).copied() else { return };
		let inside = |r: &Bounds| b.center().0 >= r.x - 8.0 && b.center().0 <= r.right() + 8.0 && b.y > ui::HEADER_H;
		let shift = |r: Bounds| {
			if b.y < r.y + 8.0 {
				b.y - r.y - 8.0
			} else if b.bottom() > r.bottom() - 8.0 {
				b.bottom() - r.bottom() + 8.0
			} else {
				0.0
			}
		};
		if let Some(r) = self.list_rect.filter(inside) {
			let list = &mut self.state.list_scrolls[AppState::tab_index(self.state.tab)];
			*list = (*list + shift(r)).clamp(0.0, self.list_max);
		} else if let Some(r) = self.detail_rect.filter(|r| inside(r) && b.y < r.bottom() + self.max_scroll + 40.0) {
			// 固定した保存の帯は、送りの対象にしない。
			let next = (self.state.current_scroll() + shift(r)).clamp(0.0, self.max_scroll);
			self.state.set_current_scroll(next);
		}
	}

	fn flush_cmds(&mut self) {
		for cmd in std::mem::take(&mut self.state.pending_cmds) {
			let _ = self.backend.engine.send(cmd);
		}
		for cmd in std::mem::take(&mut self.state.pending_setup) {
			let _ = self.backend.setup.send(cmd);
		}
		match self.state.pending_clip.take() {
			Some(ClipOp::Copy(text)) => {
				let done = self.clipboard.write(&text).is_ok();
				self.state.toast = Some(self.state.tr(if done { i18n::Msg::ToastCopied } else { i18n::Msg::ToastCopyFailed }).to_string());
			}
			Some(ClipOp::TakeKey) => {
				let text = self.clipboard.read().unwrap_or_default();
				self.state.take_key(&text);
			}
			None => {}
		}
		if std::mem::take(&mut self.state.pending_import) {
			let all = self.state.tr(i18n::Msg::ImportKind);
			if let Some(path) = rfd::FileDialog::new().add_filter(all, &["toml", "zip"]).pick_file() {
				self.state.import_profile(path);
			}
		}
		if self.state.pending_export_logs {
			self.state.pending_export_logs = false;
			let notable = self.state.log_filter == state::LogFilter::Notable;
			let name = if notable { "un-connect-records.txt" } else { "un-connect.log" };
			if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
				let content = if notable { self.state.records_text() } else { self.state.logs.iter().map(|l| format!("{}\n", l.text)).collect() };
				let _ = std::fs::write(path, content);
			}
		}
	}

	/// 標準の操作を、いまの画面で行う。
	fn control(&mut self, target: Target) {
		let wiring = self.state.tab == Tab::Flowgraph;
		let over = self.state.cmd_palette_open || self.state.quick_add_open;
		match target {
			Target::Field(edit) => {
				if let Some(field) = self.state.text_field() {
					edit_text(field, edit, &mut self.clipboard);
				}
				if edit != Edit::Copy && edit != Edit::SelectAll {
					self.state.reset_search_pick();
				}
			}
			Target::App(Act::Commands) if self.state.cmd_palette_open && !self.state.cmd_palette_here => self.state.close_cmd_palette(),
			Target::App(Act::Commands) => self.state.open_cmd_palette(),
			Target::App(Act::Find) if self.state.cmd_palette_here && self.state.cmd_palette_open => self.state.close_cmd_palette(),
			Target::App(Act::Find) if !over => {
				self.state.find_here();
				if let Some((id, _)) = &self.state.active_field {
					self.state.focused = Some(Action::FocusField(*id));
					self.reveal_focus();
				}
			}
			Target::App(Act::Save) if !over => self.save_shown(),
			Target::App(Act::Edit(Edit::Undo)) if wiring => self.state.apply(Action::UndoGraph),
			Target::App(Act::Edit(Edit::Redo)) if wiring => self.state.apply(Action::RedoGraph),
			_ => {}
		}
	}

	/// 画面に出ている「保存する」を押す。押せない時は何もしない。
	fn save_shown(&mut self) {
		self.state.commit_active_field();
		// いま書いた分で、保存の帯が出るかを決め直す。
		self.paint();
		let save = |a: &Action| matches!(a, Action::SaveGraph | Action::SaveTwitch | Action::SaveAi | Action::Prep(PrepAct::Save));
		if let Some(action) = self.hits.iter().map(|hit| hit.0).find(save) {
			self.state.apply(action);
		}
	}

	fn sync_ime(&self) {
		if let Some(w) = &self.window {
			w.set_ime_allowed(
				self.state.active_field.is_some()
					|| self.state.quick_add_open
					|| self.state.cmd_palette_open,
			);
		}
	}

	fn show_window(&self) {
		if let Some(w) = &self.window {
			w.set_visible(true);
			w.set_minimized(false);
			w.focus_window();
			w.request_redraw();
		}
	}

	fn save_placement(&mut self) {
		if let Some(w) = &self.window {
			if w.is_minimized() == Some(true) || w.is_maximized() {
				return;
			}
			let sz = w.inner_size();
			let lw = (sz.width as f32 / self.scale).round().max(0.0) as u32;
			let lh = (sz.height as f32 / self.scale).round().max(0.0) as u32;
			let pos = w.outer_position().ok().map(|p| (p.x, p.y));
			self.state.persist_window_placement(pos, (lw, lh));
		}
	}

	/// 時計の近くのアイコンを残して、窓だけを隠す。
	fn hide_window(&mut self) {
		self.state.hide_now = false;
		self.save_placement();
		self.tray.sync(true, self.state.brand.as_ref(), &self.state.i18n);
		if let Some(w) = &self.window {
			w.set_visible(false);
		}
	}

	fn request_exit(&mut self, event_loop: &ActiveEventLoop, next: state::Next) {
		if !self.state.exit_now {
			self.state.leave(next);
		}
		if self.state.hide_now {
			return self.hide_window();
		}
		// たずねる事があれば、窓を見せる。更新を待つ UNPM には、まだ終わらないと伝える。
		if !self.state.exit_now {
			if let Err(e) = un_packagemanager::decline_close() {
				self.state.push_log(backend::LogLevel::Warn, format!("Cannot answer UNPM: {e}"));
			}
			self.show_window();
			return;
		}
		self.save_placement();
		// 本体の片付けは窓を隠してから待つ。待つのは main の最後。
		if let Some(w) = &self.window {
			w.set_visible(false);
		}
		event_loop.exit();
	}

	fn paint(&mut self) {
		let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else { return };
		let dark = self.state.palette().is_dark;
		if self.last_dark != Some(dark) {
			win.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
			self.last_dark = Some(dark);
		}
		self.tray.sync(self.state.settings.system_tray_enabled, self.state.brand.as_ref(), &self.state.i18n);
		let size = win.inner_size();
		if size.width == 0 || size.height == 0 {
			return;
		}
		let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
		if surface.resize(w, h).is_err() {
			return;
		}
		self.state.sync_view();
		let Ok(mut buffer) = surface.buffer_mut() else { return };
		let out = ui::render(&mut buffer, size.width as usize, size.height as usize, self.scale, &mut self.fonts, &self.state);
		self.hits = out.hits;
		self.stops = out.stops;
		self.list_rect = out.list_rect;
		self.detail_rect = out.detail_rect;
		self.list_max = out.list_max;
		self.max_scroll = out.max_scroll;
		if let Some(c) = out.caret {
			win.set_ime_cursor_area(
				winit::dpi::PhysicalPosition::new(c.x * self.scale, c.y * self.scale),
				winit::dpi::PhysicalSize::new(c.w * self.scale, c.h * self.scale),
			);
		}
		let list = &mut self.state.list_scrolls[AppState::tab_index(self.state.tab)];
		*list = list.min(self.list_max);
		self.state.last_canvas_rect = out.canvas_rect;
		if self.state.pending_fit {
			if let Some(rect) = out.canvas_rect {
				self.state.flow_ctrl.fit_scene(rect, &self.state.flow_scene);
				wiring::keep_readable(&mut self.state.flow_ctrl.viewport, rect, &self.state.flow_scene);
				self.state.pending_fit = false;
				let out2 = ui::render(&mut buffer, size.width as usize, size.height as usize, self.scale, &mut self.fonts, &self.state);
				self.hits = out2.hits;
			}
		}
		let cur = self.state.current_scroll();
		if cur > self.max_scroll {
			self.state.set_current_scroll(self.max_scroll);
		}
		let _ = buffer.present();
	}
}

/// UN アプリに共通の操作。この窓でできる物だけを選ぶ。標準から外した物は無い。
const CONTROLS: Controls = STANDARD.pick(&[
	Act::Find,
	Act::Commands,
	Act::Save,
	Act::Edit(Edit::SelectAll),
	Act::Edit(Edit::Copy),
	Act::Edit(Edit::Cut),
	Act::Edit(Edit::Paste),
	Act::Edit(Edit::Undo),
	Act::Edit(Edit::Redo),
]);

#[test]
fn a_field_takes_undo_before_the_wiring_does() {
	use unuit_ui::controls::Input;
	let key = |c, typing| CONTROLS.key(Input::main(c), false, typing);
	assert_eq!(key('z', Typing::Field), Some(Target::Field(Edit::Undo)));
	assert_eq!(key('z', Typing::No), Some(Target::App(Act::Edit(Edit::Undo))));
	assert_eq!(key('s', Typing::Field), Some(Target::App(Act::Save)));
	assert_eq!(key('k', Typing::Composing), None);
	assert_eq!(CONTROLS.departures().count(), 0);

	// Ctrl と Alt を一緒に押して書く @ は、文字として入る。
	let mut mail = state::new_field("").unwrap();
	edit_field(&mut mail, &Key::Character("@".into()), ModifiersState::CONTROL | ModifiersState::ALT);
	edit_field(&mut mail, &Key::Character("b".into()), ModifiersState::CONTROL);
	assert_eq!(mail.value(), "@");

	let mut field = state::new_field("").unwrap();
	let mut clipboard = SystemClipboard::default();
	for text in ["あ", "い"] {
		let _ = field.commit(text);
	}
	edit_text(&mut field, Edit::Undo, &mut clipboard);
	assert_eq!(field.value(), "あ");
	edit_text(&mut field, Edit::Redo, &mut clipboard);
	assert_eq!(field.value(), "あい");
}

/// 入力欄での、選ぶ・写す・戻す。どの欄でも同じに効く。
fn edit_text(field: &mut Field, edit: Edit, clipboard: &mut SystemClipboard) {
	match edit {
		Edit::SelectAll => drop(field.key(FieldKey::SelectAll, false)),
		Edit::Copy => drop(field.transfer(Transfer::Copy, clipboard)),
		Edit::Cut => drop(field.transfer(Transfer::Cut, clipboard)),
		Edit::Paste => drop(field.transfer(Transfer::Paste, clipboard)),
		Edit::Undo => drop(field.undo()),
		Edit::Redo => drop(field.redo()),
	}
}

/// 入力欄に共通の、書く・消す・動く。
fn edit_field(field: &mut Field, key: &Key, mods: ModifiersState) {
	let shift = mods.shift_key();
	match key {
		Key::Named(NamedKey::Space) => drop(field.insert(" ")),
		Key::Named(named) => {
			let key = match named {
				NamedKey::Backspace => FieldKey::Backspace,
				NamedKey::Delete => FieldKey::Delete,
				NamedKey::ArrowLeft => FieldKey::Move(FieldMotion::Left),
				NamedKey::ArrowRight => FieldKey::Move(FieldMotion::Right),
				NamedKey::Home => FieldKey::Move(FieldMotion::Home),
				NamedKey::End => FieldKey::Move(FieldMotion::End),
				_ => return,
			};
			let _ = field.key(key, shift);
		}
		// 欧州の配列では、Ctrl と Alt を一緒に押して @ などを書く。
		Key::Character(s) if !mods.super_key() && mods.control_key() == mods.alt_key() => drop(field.insert(s)),
		_ => {}
	}
}

impl ApplicationHandler<AppEvent> for ShellApp {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.window.is_some() {
			return;
		}
		let title = format!("U.N. Connect - {}", self.state.version);
		let init_w = self.state.settings.window_w.unwrap_or(1360).max(980) as f64;
		let init_h = self.state.settings.window_h.unwrap_or(820).max(640) as f64;
		let mut attrs = Window::default_attributes()
			.with_title(title)
			.with_inner_size(winit::dpi::LogicalSize::new(init_w, init_h))
			.with_min_inner_size(winit::dpi::LogicalSize::new(980.0, 640.0));
		if let (Some(wx), Some(wy)) = (self.state.settings.window_x, self.state.settings.window_y) {
			if wx > -10000 && wy > -10000 && wx < 20000 && wy < 20000 {
				attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(wx, wy));
			}
		}
		if let Some(brand) = &self.state.brand {
			if let Ok(icon) = WindowIcon::from_rgba(brand.rgba.clone(), brand.width as u32, brand.height as u32) {
				attrs = attrs.with_window_icon(Some(icon));
			}
		}
		let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
		if let Some(wt) = window.theme() {
			self.state.os_dark = Some(wt == WinitTheme::Dark);
		}
		let dark = self.state.palette().is_dark;
		window.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
		let context = softbuffer::Context::new(window.clone()).expect("create softbuffer context");
		let surface = softbuffer::Surface::new(&context, window.clone()).expect("create softbuffer surface");
		self.scale = window.scale_factor() as f32;
		self.last_dark = Some(dark);
		self.window = Some(window.clone());
		self.surface = Some(surface);
		self.tray.sync(self.state.settings.system_tray_enabled, self.state.brand.as_ref(), &self.state.i18n);
		if self.state.settings.auto_start_engine && self.state.guard_blocked.is_none() {
			self.state.apply(Action::StartEngine);
			self.flush_cmds();
		}
		window.request_redraw();
	}

	fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
		match event {
			AppEvent::TrayShow => self.show_window(),
			AppEvent::TrayTogglePause => {
				self.state.apply(Action::TogglePause);
				self.flush_cmds();
			}
			AppEvent::TrayStopEngine => {
				self.state.apply(Action::StopEngine);
				self.flush_cmds();
			}
			AppEvent::TrayQuit => self.request_exit(event_loop, state::Next::Exit),
			AppEvent::CloseToUpdate => self.request_exit(event_loop, state::Next::Update),
			other => {
				let redraw = self.state.handle_backend_event(other);
				// 知らせを受けて出た頼み事は、次の操作を待たずに送る。
				self.flush_cmds();
				if redraw && let Some(w) = &self.window {
					w.request_redraw();
				}
			}
		}
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		if self.state.hide_now {
			self.hide_window();
		}
		if self.state.exit_now {
			self.request_exit(event_loop, state::Next::Exit);
			return;
		}
		// 譜面は、流れる出来事が画面にある間だけ動かす。隠れている間は描かない。
		// 読みを直している間は、その出来事を消さない。
		let fixing = self.state.words.fixing.then_some(self.state.pinned_cause).flatten();
		self.state.score.prune(score::unix_now(), fixing);
		let watch = self.state.tab == Tab::Control
			&& !self.state.settings.stage_symbols
			&& !self.state.needs_first_purpose()
			&& self.window.as_ref().is_some_and(|w| w.is_visible() != Some(false) && w.is_minimized() != Some(true));
		if self.watching != watch {
			self.watching = watch;
			let _ = self.stage.send(watch);
			if !watch {
				self.state.cast.clear();
			}
		}
		let moving = self.state.tab == Tab::Control
			&& self.state.home() == prep::Home::Line
			&& self.state.api.online
			&& !self.state.score.chains.is_empty()
			&& self.window.as_ref().is_some_and(|w| w.is_visible() != Some(false) && w.is_minimized() != Some(true));
		let had_toast = self.state.toast.is_some();
		let toast_until = self.state.age_toast();
		if had_toast
			&& toast_until.is_none()
			&& let Some(w) = &self.window
		{
			w.request_redraw();
		}
		if moving {
			// 1画素進むごとに1枚。手前にない間は2画素ごとにして、配信やゲームの邪魔をしない。
			let focused = self.window.as_ref().is_some_and(|w| w.has_focus());
			let step = if focused { 1.0 } else { 2.0 };
			let frame = Duration::from_secs_f32(step / (ui::PX_PER_SEC * self.scale));
			let now = Instant::now();
			if self.next_frame.is_none_or(|at| at <= now) {
				self.next_frame = Some(now + frame);
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame.unwrap_or(now + frame)));
		} else {
			self.next_frame = None;
			event_loop.set_control_flow(toast_until.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
		}
		if self.state.tab == Tab::Flowgraph && self.state.decay_pulses(0.032) {
			if let Some(w) = &self.window {
				w.request_redraw();
			}
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
		match event {
			WindowEvent::CloseRequested => self.request_exit(event_loop, state::Next::Close),
			WindowEvent::ThemeChanged(wt) => {
				self.state.os_dark = Some(wt == WinitTheme::Dark);
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
			WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
				self.scale = scale_factor as f32;
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::RedrawRequested => self.paint(),
			WindowEvent::CursorMoved { position, .. } => {
				self.cursor = (position.x as f32 / self.scale, position.y as f32 / self.scale);
				if self.state.tab == Tab::Flowgraph {
					if let Some(rect) = self.state.last_canvas_rect {
						let (scene, full) = (&self.state.flow_scene, &self.state.flow_full);
						let dirty = self.state.flow_ctrl.on_pointer_move(rect, scene, [self.cursor.0, self.cursor.1], |fn_id, fp, tn_id, tp| {
							flowgraph::can_connect(full, fn_id, fp, tn_id, tp)
						});
						self.state.follow_wire([self.cursor.0, self.cursor.1]);
						if dirty {
							if let Some(w) = &self.window {
								w.request_redraw();
							}
						}
					}
				}
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				if hit != self.state.hovered {
					self.state.hovered = hit;
					if let Some(w) = &self.window {
						w.set_cursor(match hit {
							Some(Action::FocusField(_)) => CursorIcon::Text,
							Some(_) => CursorIcon::Pointer,
							None => CursorIcon::Default,
						});
						w.request_redraw();
					}
				}
			}
			WindowEvent::MouseInput { state: btn_state, button, .. } => {
				let hit = self.hit_test(self.cursor.0, self.cursor.1);
				let in_canvas = self.state.tab == Tab::Flowgraph
					&& self.state.last_canvas_rect.is_some_and(|r| r.contains(self.cursor.0, self.cursor.1));
				// 図の上に重なったボタンは、図より先に受ける。離した時は、図のドラッグを必ず終わらせる。
				let for_canvas = hit.is_none() || (btn_state == ElementState::Released && self.state.pressed.is_none());
				if in_canvas && for_canvas && self.state.ask.is_none() && !self.state.flow_list_open && !self.state.quick_add_open && !self.state.cmd_palette_open && (button == MouseButton::Left || button == MouseButton::Middle || button == MouseButton::Right) {
					if let Some(rect) = self.state.last_canvas_rect {
						let pan_btn = button == MouseButton::Middle || button == MouseButton::Right;
						let cmds = match btn_state {
							ElementState::Pressed => self.state.flow_ctrl.on_pointer_down_with_mods(
								rect,
								&self.state.flow_scene,
								[self.cursor.0, self.cursor.1],
								pan_btn,
								self.mods.shift_key(),
								self.mods.alt_key(),
							),
							ElementState::Released => self.state.flow_ctrl.on_pointer_up(
								rect,
								&self.state.flow_scene,
							),
						};
						self.state.apply_flow_commands(cmds);
						if let Some(w) = &self.window {
							w.request_redraw();
						}
					}
					return;
				}
				if button == MouseButton::Left {
					match btn_state {
						ElementState::Pressed => {
							self.state.pressed = hit;
							self.state.focused = None;
							if self.state.flow_list_open && hit.is_none() {
								self.state.flow_list_open = false;
							}
							if hit.is_none() && self.state.active_field.is_some() {
								self.state.commit_active_field();
								self.sync_ime();
							}
							if let Some(w) = &self.window {
								w.request_redraw();
							}
						}
						ElementState::Released => {
							let down = self.state.pressed.take();
							if down.is_some() && down == hit {
								if let Some(action) = hit {
									self.state.apply(action);
									self.sync_ime();
									self.flush_cmds();
								}
							}
							if let Some(w) = &self.window {
								w.request_redraw();
							}
						}
					}
				}
			}
			WindowEvent::MouseWheel { delta, .. } => {
				let dy = match delta {
					MouseScrollDelta::LineDelta(_, y) => y * 42.0,
					MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / self.scale,
				};
				if self.state.ask.is_some() {
					return;
				}
				if self.state.quick_add_open {
					let last = self.state.filtered_quick_add().len().saturating_sub(1);
					let at = self.state.quick_add_selected;
					self.state.quick_add_selected = if dy < 0.0 { (at + 1).min(last) } else { at.saturating_sub(1) };
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if self.state.tab == Tab::Flowgraph {
					if let Some(rect) = self.state.last_canvas_rect {
						if self.state.flow_ctrl.on_wheel(rect, [self.cursor.0, self.cursor.1], dy) {
							if let Some(w) = &self.window {
								w.request_redraw();
							}
							return;
						}
					}
				}
				if self.list_rect.is_some_and(|r| self.cursor.0 < r.right() + 12.0 && self.cursor.1 > r.y) {
					let list = &mut self.state.list_scrolls[AppState::tab_index(self.state.tab)];
					*list = (*list - dy).clamp(0.0, self.list_max);
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				let cur = self.state.current_scroll();
				let next = (cur - dy).clamp(0.0, self.max_scroll);
				if (next - cur).abs() > 0.5 {
					self.state.set_current_scroll(next);
					if let Some(w) = &self.window {
						w.request_redraw();
					}
				}
			}
			WindowEvent::Ime(ime) => {
				let Some(field) = self.state.text_field() else { return };
				match ime {
					Ime::Preedit(t, _) => drop(field.preedit(&t, None)),
					Ime::Commit(t) => drop(field.commit(&t)),
					_ => {}
				}
				self.state.reset_search_pick();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			WindowEvent::KeyboardInput { event: key_ev, .. } if key_ev.state == ElementState::Pressed => {
				// たずねている間は、答えだけを受け取る。
				if let Some(ask) = self.state.ask {
					match &key_ev.logical_key {
						Key::Named(NamedKey::Escape) => self.state.apply(Action::Answer(2)),
						Key::Named(NamedKey::Enter | NamedKey::Space) if self.state.focused.is_some() => {
							if let Some(action) = self.state.focused.take() {
								self.state.apply(action);
							}
						}
						Key::Named(NamedKey::Enter) if matches!(ask, state::Ask::Leave(_)) => self.state.apply(Action::Answer(0)),
						Key::Named(NamedKey::Tab) => self.move_focus(self.mods.shift_key()),
						_ => {}
					}
					self.flush_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				let typing = match self.state.text_field() {
					None => Typing::No,
					Some(field) if field.composing() => Typing::Composing,
					Some(_) => Typing::Field,
				};
				let target = controls::key(&key_ev.logical_key, key_ev.physical_key, self.mods).and_then(|input| CONTROLS.key(input, key_ev.repeat, typing));
				if let Some(target) = target {
					self.control(target);
					self.sync_ime();
					self.flush_cmds();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if self.state.cmd_palette_open {
					match &key_ev.logical_key {
						Key::Named(NamedKey::Escape) => self.state.close_cmd_palette(),
						Key::Named(NamedKey::ArrowDown) => {
							let len = self.state.cmd_palette_items().len();
							if len > 0 {
								self.state.cmd_palette_selected = (self.state.cmd_palette_selected + 1).min(len - 1);
							}
						}
						Key::Named(NamedKey::ArrowUp) => {
							self.state.cmd_palette_selected = self.state.cmd_palette_selected.saturating_sub(1);
						}
						Key::Named(NamedKey::Enter) => {
							let idx = self.state.cmd_palette_selected;
							self.state.execute_cmd_palette(idx);
							self.flush_cmds();
						}
						key => {
							if let Some(field) = self.state.text_field() {
								edit_field(field, key, self.mods);
								self.state.reset_search_pick();
							}
						}
					}
					self.sync_ime();
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if self.state.quick_add_open {
					match &key_ev.logical_key {
						Key::Named(NamedKey::Escape) => self.state.close_quick_add(),
						Key::Named(NamedKey::ArrowDown) => {
							let len = self.state.filtered_quick_add().len();
							if len > 0 {
								self.state.quick_add_selected = (self.state.quick_add_selected + 1).min(len - 1);
							}
						}
						Key::Named(NamedKey::ArrowUp) => {
							self.state.quick_add_selected = self.state.quick_add_selected.saturating_sub(1);
						}
						Key::Named(NamedKey::Enter) => {
							let idx = self.state.quick_add_selected;
							self.state.insert_quick_add(idx);
						}
						key => {
							if let Some(field) = self.state.text_field() {
								edit_field(field, key, self.mods);
								self.state.reset_search_pick();
							}
						}
					}
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}
				if self.state.active_field.is_some() {
					let mut commit = false;
					let mut cancel = false;
					let mut leave = None;
					let shift = self.mods.shift_key();
					if let Some((_, field)) = &mut self.state.active_field {
						match &key_ev.logical_key {
							Key::Named(NamedKey::Enter) if !field.composing() => commit = true,
							Key::Named(NamedKey::Escape) => cancel = true,
							Key::Named(NamedKey::Tab) => leave = Some(shift),
							key => edit_field(field, key, self.mods),
						}
					}
					if let Some(back) = leave {
						self.state.focused = self.state.active_field.as_ref().map(|(id, _)| Action::FocusField(*id));
						self.state.commit_active_field();
						self.move_focus(back);
						// 次も入力欄なら、そのまま書ける。
						if let Some(action @ Action::FocusField(_)) = self.state.focused {
							self.state.apply(action);
						}
						self.sync_ime();
					}
					if commit {
						self.state.enter_field();
						self.sync_ime();
					} else if cancel {
						self.state.active_field = None;
						self.sync_ime();
					}
					if let Some(w) = &self.window {
						w.request_redraw();
					}
					return;
				}

				if !self.mods.control_key() {
					match &key_ev.logical_key {
						Key::Named(NamedKey::Tab) if self.state.tab != Tab::Flowgraph => self.move_focus(self.mods.shift_key()),
						Key::Named(NamedKey::Enter | NamedKey::Space) if self.state.focused.is_some() => {
							if let Some(action) = self.state.focused {
								self.state.apply(action);
								self.sync_ime();
							}
						}
						Key::Named(NamedKey::ArrowUp) => self.move_row(-1),
						Key::Named(NamedKey::ArrowDown) => self.move_row(1),
						Key::Named(NamedKey::ArrowLeft) if self.state.tab == Tab::Control => self.state.walk_chains(-1),
						Key::Named(NamedKey::ArrowRight) if self.state.tab == Tab::Control => self.state.walk_chains(1),
						Key::Named(NamedKey::Escape) if self.state.tab == Tab::Control => {
							self.state.focused = None;
							self.state.pinned_cause = None;
							self.state.words.fixing = false;
						}
						Key::Character(s) if s == "1" => self.state.apply(Action::SelectTab(Tab::Control)),
						Key::Character(s) if s == "2" => self.state.apply(Action::SelectTab(Tab::Prepare)),
						Key::Character(s) if s == "3" => self.state.apply(Action::SelectTab(Tab::Features)),
						Key::Character(s) if s == "4" => self.state.apply(Action::SelectTab(Tab::Flowgraph)),
						Key::Character(s) if s == "5" => self.state.apply(Action::SelectTab(Tab::Connect)),
						Key::Character(s) if s == "6" => self.state.apply(Action::SelectTab(Tab::Recap)),
						Key::Character(s) if s == "7" => self.state.apply(Action::SelectTab(Tab::System)),
						Key::Character(s) if self.state.tab == Tab::Flowgraph && s.eq_ignore_ascii_case("f") => self.state.apply(Action::FocusSelection),
						Key::Character(s) if self.state.tab == Tab::Flowgraph && s.eq_ignore_ascii_case("g") => self.state.apply(Action::ToggleGridSnap),
						Key::Character(s) if self.state.tab == Tab::Flowgraph && s.eq_ignore_ascii_case("w") => self.state.apply(Action::ToggleWireRouting),
						Key::Character(s) if self.state.tab == Tab::Flowgraph && s.eq_ignore_ascii_case("c") => self.state.apply(Action::GroupSelected),
						Key::Named(NamedKey::Space) | Key::Named(NamedKey::Tab) if self.state.tab == Tab::Flowgraph => self.state.apply(Action::OpenQuickAdd),
						Key::Named(NamedKey::Delete) if self.state.tab == Tab::Flowgraph => {
							if let Some(cmd) = self.state.flow_ctrl.on_delete_key() {
								self.state.apply_flow_commands(vec![cmd]);
							}
						}
						Key::Named(NamedKey::Escape) => {
							self.state.focused = None;
							self.state.flow_list_open = false;
							self.state.flow_ctrl.clear_selection();
						}
						_ => {}
					}
				}
				self.flush_cmds();
				if let Some(w) = &self.window {
					w.request_redraw();
				}
			}
			_ => {}
		}
	}
}

fn main() {
	let args: Vec<String> = std::env::args().skip(1).collect();
	if let Some(pos) = args.iter().position(|a| a == "--preview-screenshot") {
		let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("target/review/previews"));
		if let Err(e) = render_preview_screenshots(&dir) {
			eprintln!("preview failed: {e}");
			std::process::exit(1);
		}
		return;
	}
	if let Some(pos) = args.iter().position(|a| a == "--catalog-screenshot") {
		let file = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("docs/releases/unpm-console.png"));
		if let Err(e) = render_catalog_screenshot(&file) {
			eprintln!("catalog screenshot failed: {e}");
			std::process::exit(1);
		}
		return;
	}

	let guard = unpm_guard::check_current_exe();
	let fonts = load_font_set().expect("load fonts");
	let mut state = AppState::new(fonts.has_japanese);
	if guard != unpm_guard::GuardStatus::Clear {
		state.guard_blocked = Some(format!("{guard:?}"));
	}

	let event_loop = EventLoop::<AppEvent>::with_user_event().build().expect("event loop");
	let proxy = event_loop.create_proxy();
	let tray = TrayController::new(proxy.clone());
	let to_loop = proxy.clone();
	if let Err(e) = un_packagemanager::on_close_request(move || drop(to_loop.send_event(AppEvent::CloseToUpdate))) {
		state.push_log(backend::LogLevel::Warn, format!("UNPM cannot close this app for updates: {e}"));
	}
	let (stage, mode) = std::sync::mpsc::channel();
	let target = proxy.clone();
	std::thread::spawn(move || {
		if let Err(e) = portraits::listen(mode, |cast| target.send_event(AppEvent::Cast(cast)).is_ok()) {
			eprintln!("UNC stage: {e}");
		}
	});
	let backend = spawn_backend(proxy, state.settings.api_port);
	let mut app = ShellApp {
		stage,
		watching: false,
		window: None,
		surface: None,
		fonts,
		state,
		backend,
		tray,
		clipboard: SystemClipboard::default(),
		hits: Vec::new(),
		stops: Vec::new(),
		list_rect: None,
		detail_rect: None,
		list_max: 0.0,
		max_scroll: 0.0,
		cursor: (0.0, 0.0),
		scale: 1.0,
		mods: ModifiersState::default(),
		last_dark: None,
		next_frame: None,
	};
	let _ = event_loop.run_app(&mut app);
	app.backend.close(app.state.stop_all);
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 1枚の描画時間。`cargo test --release -p un-connect frame_cost -- --ignored --nocapture`
	#[test]
	#[ignore = "measurement"]
	fn frame_cost() {
		let mut fonts = load_font_set().unwrap();
		let (w, h) = (2040usize, 1230usize);
		let mut buf = vec![0u32; w * h];
		for (name, tab, empty) in [("live", Tab::Control, false), ("live without events", Tab::Control, true), ("connections", Tab::Connect, false)] {
			let mut state = AppState::preview_sample(tab, ThemePreference::AnnularEclipse, "ja-JP");
			if empty {
				state.show_sample_case(2);
			}
			ui::render(&mut buf, w, h, 1.5, &mut fonts, &state);
			let start = Instant::now();
			for _ in 0..60 {
				ui::render(&mut buf, w, h, 1.5, &mut fonts, &state);
			}
			println!("{name}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 60.0);
		}
		let copy = buf.clone();
		let start = Instant::now();
		for _ in 0..60 {
			buf.copy_from_slice(&copy);
			std::hint::black_box(&mut buf);
		}
		println!("copy only: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 60.0);
	}
}
