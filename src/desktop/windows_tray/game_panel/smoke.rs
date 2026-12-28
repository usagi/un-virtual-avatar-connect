//! Explicit local WebView2 acceptance. No VAC runtime, OBS or Twitch transport.
use super::*;
use std::{path::PathBuf, thread, time::Duration};
use tauri::WebviewWindow;
use webview2_com::{CapturePreviewCompletedHandler, Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG};
use windows_webview::{Win32::UI::Shell::SHCreateStreamOnFileEx, core::HSTRING};

pub(super) fn directory() -> PathBuf {
	let dir = PathBuf::from(std::env::var_os("VAC_PREP_REVIEW_DIR").expect("isolated review folder"));
	assert_eq!(
		std::fs::read_to_string(dir.join(".review")).unwrap().trim(),
		"isolated-game-prep-v1"
	);
	dir
}

fn capture(view: &WebviewWindow, name: &str) {
	let path = directory().join(format!("{name}.png"));
	let (tx, rx) = std::sync::mpsc::channel();
	view.with_webview(move |web| {
		let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
			let _ = tx.send(result.is_ok());
			Ok(())
		}));
		// STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE. Capture only the test WebView.
		unsafe {
			let stream = SHCreateStreamOnFileEx(&HSTRING::from(path.as_os_str()), 0x1011, 0, true, None).unwrap();
			web.controller()
				.CoreWebView2()
				.unwrap()
				.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler)
				.unwrap();
		}
	})
	.unwrap();
	assert!(rx.recv_timeout(Duration::from_secs(6)).unwrap());
}
fn exercise(app: &AppHandle) {
	let pause = |ms| thread::sleep(Duration::from_millis(ms));
	pause(1500);
	game_panel(false, -1, "center").unwrap();
	let panel = app.get_webview_window("prep-panel").unwrap();
	pause(1600);
	capture(&panel, "native-list");
	panel.eval("document.querySelector('#row0')?.click()").unwrap();
	pause(450);
	capture(&panel, "native-edit");
	panel.eval("document.querySelector('footer button.primary')?.click()").unwrap();
	pause(1900);
	let before = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
	game_panel(true, -1, "bottom-right").unwrap();
	pause(1300);
	let notice = app.get_webview_window("prep-notice").unwrap();
	capture(&notice, "native-notice");
	let after = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
	assert_ne!(after.0, notice.hwnd().unwrap().0);
	println!("foreground unchanged: {}", before == after);
	assert!(panel.is_visible().unwrap() && notice.is_visible().unwrap());
	game_panel(true, -1, "dismiss").unwrap();
	game_panel(false, -1, "dismiss").unwrap();
}
#[test]
#[ignore = "requires gui/tests/game-prep-fixture.mjs and an isolated WebView2 directory"]
fn native_game_prep() {
	let mut context = tauri::generate_context!("./tauri.conf.json");
	context.config_mut().identifier = "network.usagi.vac.gameprep-review".into();
	let url: tauri::Url = "http://127.0.0.1:51794/gui/".parse().unwrap();
	let (tx, rx) = std::sync::mpsc::channel();
	let app = tauri::Builder::default()
		.any_thread()
		.setup(move |app| {
			install(app.handle().clone(), url.clone());
			WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
				.data_directory(directory().join("webview"))
				.visible(false)
				.initialization_script("window.__vacGameHost=true;window.open=()=>null;")
				.build()?;
			let handle = app.handle().clone();
			thread::spawn(move || {
				let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exercise(&handle))).is_ok();
				tx.send(ok).unwrap();
				handle.exit(0);
			});
			Ok(())
		})
		.build(context)
		.unwrap();
	app.run_return(|_, _| {});
	assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
}
