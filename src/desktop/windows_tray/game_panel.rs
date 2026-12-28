use serde_json::{Value, json};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

#[cfg(test)]
mod smoke;
static DESKTOP: OnceLock<(AppHandle, tauri::Url)> = OnceLock::new();
static SERIAL: Mutex<()> = Mutex::new(());
pub(super) fn install(app: AppHandle, mut url: tauri::Url) {
	url.set_query(None);
	url.set_fragment(None);
	let _ = DESKTOP.set((app, url));
}
pub(super) fn open_from_tray() {
	tauri::async_runtime::spawn_blocking(|| {
		if let Err(e) = game_panel(false, -1, "center") {
			log::warn!("{e}");
		}
	});
}
// Register only the explicit shortcut, without a keyboard hook or input polling.
pub(crate) fn hotkey(enable: bool) -> Result<Value, &'static str> {
	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::{
		System::Threading::GetCurrentThreadId,
		UI::{
			Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
			WindowsAndMessaging::{GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT},
		},
	};
	static THREAD: Mutex<Option<(u32, std::thread::JoinHandle<()>)>> = Mutex::new(None);
	let mut thread = THREAD.lock().map_err(|_| "ショートカットを設定できません")?;
	if DESKTOP.get().is_none() {
		return Err("デスクトップ版が必要です");
	}
	if !enable {
		if let Some((id, handle)) = thread.take() {
			// SAFETY: only signal our own worker's message queue.
			unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) }.map_err(|_| "ショートカット解除失敗")?;
			let _ = handle.join();
		}
	} else if thread.is_none() {
		let (send, recv) = std::sync::mpsc::channel();
		let handle = std::thread::Builder::new()
			.name("vac-prep-shortcut".into())
			.spawn(move || {
				// SAFETY: all registration, message processing and cleanup happen on this thread.
				unsafe {
					let mut msg = MSG::default();
					let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
					if RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'G' as u32).is_err() {
						return;
					}
					if send.send(GetCurrentThreadId()).is_ok() {
						while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
							if msg.message == WM_HOTKEY && msg.wParam.0 == 1 {
								open_from_tray();
							}
						}
					}
					let _ = UnregisterHotKey(None, 1);
				}
			})
			.map_err(|_| "ショートカットを開始できません")?;
		let id = recv.recv().map_err(|_| "Ctrl + Alt + G は使用中です")?;
		*thread = Some((id, handle));
	}
	Ok(json!({}))
}

pub(crate) fn game_panel(notice: bool, monitor: i32, corner: &str) -> Result<Value, &'static str> {
	let _guard = SERIAL.lock().map_err(|_| "パネルを開けません")?;
	let (app, base) = DESKTOP.get().ok_or("デスクトップ版で開いてください")?;
	let label = if notice { "prep-notice" } else { "prep-panel" };
	if corner == "dismiss" {
		if let Some(view) = app.get_webview_window(label) {
			view.destroy().map_err(|_| "閉じられません")?;
		}
		return Ok(json!({}));
	}
	if let Some(view) = app.get_webview_window(label) {
		if !notice {
			let _ = view.unminimize();
			view.set_focus().map_err(|_| "パネルを表示できません")?;
		}
		return Ok(json!({}));
	}
	let monitors = app.available_monitors().map_err(|_| "モニターを取得できません")?;
	let primary = app.primary_monitor().ok().flatten();
	let secondary = monitors
		.iter()
		.find(|m| Some(m.position()) != primary.as_ref().map(|p| p.position()));
	let target = match monitor {
		-1 => secondary.or(primary.as_ref()),
		n => monitors.get(n as usize),
	}
	.ok_or("通知先モニターを確認してください")?;
	if notice {
		use windows::Win32::{
			Foundation::RECT,
			UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect},
		};
		let mut rect = RECT::default();
		// SAFETY: no input is injected and no window state is changed.
		if unsafe { GetWindowRect(GetForegroundWindow(), &mut rect) }.is_ok()
			&& rect.left <= target.position().x
			&& rect.top <= target.position().y
			&& rect.right >= target.position().x + target.size().width as i32
			&& rect.bottom >= target.position().y + target.size().height as i32
		{
			return Ok(json!({"suppressed":true}));
		}
	}
	let area = target.work_area();
	let scale = target.scale_factor();
	let (width, height): (f64, f64) = if notice { (410.0, 224.0) } else { (548.0, 680.0) };
	let w = width.min(area.size.width as f64 / scale);
	let h = height.min(area.size.height as f64 / scale);
	let dx = area.size.width as i32 - (w * scale).round() as i32;
	let dy = area.size.height as i32 - (h * scale).round() as i32;
	let pad = (16.0 * scale) as i32;
	let x = if corner.contains("left") {
		pad.min(dx)
	} else if corner.contains("right") {
		(dx - pad).max(0)
	} else {
		dx / 2
	};
	let y = if corner.contains("top") {
		pad.min(dy)
	} else if corner.contains("bottom") {
		(dy - pad).max(0)
	} else {
		dy / 2
	};
	let mut url = base.clone();
	url.query_pairs_mut().append_pair("gamePrep", label);
	let origin = url.origin();
	let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
		.title("配信準備 · U.N. VAC")
		.inner_size(w, h)
		.visible(false)
		.focused(false)
		.focusable(!notice)
		.decorations(false)
		.resizable(false)
		.skip_taskbar(notice)
		.always_on_top(true)
		.content_protected(true)
		.initialization_script("window.__vacGamePanel = true")
		.on_navigation(move |u| u.origin() == origin);
	#[cfg(feature = "desktop-native-review")]
	let builder = builder.data_directory(
		super::ui::prepare_native_review()
			.map_err(|_| "レビュー環境エラー")?
			.join("webview"),
	);
	#[cfg(test)]
	let builder = builder.data_directory(smoke::directory().join("webview"));
	let view = builder.build().map_err(|_| "パネルを作成できません")?;
	let pos = PhysicalPosition::new(area.position.x + x, area.position.y + y);
	if view
		.set_position(pos)
		.and_then(|_| view.set_size(tauri::LogicalSize::new(w, h)))
		.and_then(|_| view.show())
		.is_err()
	{
		let _ = view.destroy();
		return Err("パネルを表示できません");
	}
	if !notice {
		let _ = view.set_focus();
	}
	Ok(json!({}))
}
