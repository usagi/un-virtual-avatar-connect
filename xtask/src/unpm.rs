//! The U.N. Connect package: the app window, the engine, speech recognition and English readings.
//!
//! Whisper runs on the graphics chip through Vulkan. The CPU workers take over where that fails.

use crate::unpm_pack::{self as pack, App, Options};
use crate::{SttWorkerBackend, short_stt_worker_target_dir};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Name in the Vosk distribution, name in the package. UNPM file names cannot contain "+".
const VOSK: [(&str, &str); 4] = [
	("libvosk.dll", "libvosk.dll"),
	("libgcc_s_seh-1.dll", "libgcc_s_seh-1.dll"),
	(CPP, CPP_PACKAGED),
	("libwinpthread-1.dll", "libwinpthread-1.dll"),
];
const CPP: &str = "libstdc++-6.dll";
const CPP_PACKAGED: &str = "libstdcxx-6.dll";
const CHANGES: &str = "# Vosk 0.3.45 runtime: changes in this package\n\n\
	The four DLLs come from the official vosk-win64-0.3.45.zip and differ from it only as follows.\n\n\
	- libstdc++-6.dll is named libstdcxx-6.dll, and the DLLs that load it use that name.\n\
	- Debug sections were removed from the GCC and winpthreads DLLs. Code and data are unchanged.\n";
const READINGS: [&str; 6] = [
	"english2kana-v1.onnx",
	"tokenizer_english.json",
	"tokenizer_kana.json",
	"known-readings.tsv",
	"jmdict-readings.tsv",
	"cmudict.dict",
];

pub fn make_unpm_package(repo: &Path, args: Vec<OsString>) -> Result<()> {
	let app: toml::Table = toml::from_str(&fs::read_to_string(repo.join("apps/un-connect/Cargo.toml"))?)?;
	let version = app["package"]["version"].as_str().context("version of un-connect")?;
	let o = Options::parse(repo, version, args)?;
	let parts = o.target.join("parts");
	fs::create_dir_all(&parts)?;
	if !o.skip_build {
		pack::run(pack::cargo(repo, "un-connect", &o.target, "3")?.args(["-p", "un-connect"]))?;
		pack::run(pack::cargo(repo, "un-connect", &o.target.join("engine"), "s")?.args([
			"-p",
			"virtual-avatar-connect",
			"--no-default-features",
			"--features",
			"voice-vosk,voice-whisper",
			"--bin",
			"un-connect-cli",
		]))?;
		let plain = |e: Box<dyn std::error::Error>| anyhow!("{e}");
		for backend in [SttWorkerBackend::Cpu, SttWorkerBackend::CpuAvx2, SttWorkerBackend::Vulkan] {
			crate::build_stt_worker(repo, &short_stt_worker_target_dir(repo, backend), &parts, backend).map_err(plain)?;
		}
		crate::build_english2kana_worker(repo, &parts).map_err(plain)?;
	}
	let engine = o.target.join("engine/release");
	crate::validate_vosk_notice(repo, &engine).map_err(|e| anyhow!("{e}"))?;
	for (name, packaged) in VOSK {
		let mut dll = without_debug(&fs::read(engine.join(name))?).with_context(|| name.to_owned())?;
		rename(&mut dll, CPP, CPP_PACKAGED);
		fs::write(parts.join(packaged), dll)?;
	}
	fs::write(parts.join("VOSK-CHANGES.md"), CHANGES)?;
	let readings = crate::english2kana::verified_runtime_dir(repo).map_err(|e| anyhow!("{e}"))?;
	let rust = parts.join("THIRD-PARTY-RUST.txt");
	pack::run(
		Command::new("python")
			.current_dir(repo)
			.arg("scripts/collect-release-rust-licenses.py")
			.arg(&rust)
			.arg("portable"),
	)?;

	let mut files = vec![
		("un-connect.exe", o.program("un-connect.exe")),
		("un-connect-cli.exe", engine.join("un-connect-cli.exe")),
		("vac-stt-worker-cpu.exe", parts.join("vac-stt-worker-cpu.exe")),
		("vac-stt-worker-cpu-avx2.exe", parts.join("vac-stt-worker-cpu-avx2.exe")),
		("vac-stt-worker-vulkan.exe", parts.join("vac-stt-worker-vulkan.exe")),
		("vac-english2kana-worker.exe", parts.join("vac-english2kana-worker.exe")),
		("LICENSE", repo.join("LICENSE")),
	];
	files.extend(VOSK.map(|(_, name)| (name, parts.join(name))));
	files.extend(READINGS.map(|name| (name, readings.join(name))));

	let mut notices = vec![
		"apps/un-connect/LICENSE.unuit".into(),
		parts.join("VOSK-CHANGES.md"),
		"licenses/Vosk-0.3.45.txt".into(),
	];
	notices.extend(crate::VOSK_RUNTIME_NOTICES.iter().map(|name| repo.join("licenses").join(name)));
	notices.extend(
		[
			"README.english2kana-dataset.md",
			"LICENSE.english2kana",
			"LICENSE.arpakana",
			"LICENSE.cmudict",
			"LICENSE.jmdict",
		]
		.map(|name| readings.join(name)),
	);
	notices.push(rust);
	let app = App {
		id: "un-connect",
		repository: "usagi/un-virtual-avatar-connect",
		files,
		docs: &[
			("README.md", "README.md"),
			("manual.ja.md", "docs/manual.ja.md"),
			("manual.en.md", "docs/manual.en.md"),
			("manual-live.png", "docs/images/manual-live.png"),
			("manual-connections.png", "docs/images/manual-connections.png"),
			("manual-setups.png", "docs/images/manual-setups.png"),
			("manual-recap.png", "docs/images/manual-recap.png"),
		],
		projects: &["apps/un-connect"],
		notices,
	};
	pack::package(repo, &app, &o)?;
	Ok(())
}

/// Change a DLL name inside a DLL. Both names have the same length, so nothing moves.
fn rename(dll: &mut [u8], from: &str, to: &str) {
	assert_eq!(from.len(), to.len());
	let mut at = 0;
	while let Some(found) = dll[at..].windows(from.len()).position(|w| w == from.as_bytes()) {
		at += found;
		dll[at..at + to.len()].copy_from_slice(to.as_bytes());
	}
}

/// Drop the DWARF debug sections at the end of a MinGW DLL (22 of the 26 MB of libstdc++).
/// Code and data stay byte for byte the same.
fn without_debug(dll: &[u8]) -> Result<Vec<u8>> {
	let u16_at = |at: usize| {
		dll.get(at..at + 2)
			.map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
			.context("short file")
	};
	let u32_at = |at: usize| {
		dll.get(at..at + 4)
			.map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
			.context("short file")
	};
	let pe = u32_at(0x3c)?;
	ensure!(dll.get(pe..pe + 4) == Some(b"PE\0\0"), "not a PE file");
	let count = u16_at(pe + 6)?;
	let (symbols, symbol_count) = (u32_at(pe + 12)?, u32_at(pe + 16)?);
	let optional = pe + 24;
	let table = optional + u16_at(pe + 20)?;
	let strings = symbols + symbol_count * 18;
	let is_debug = |i: usize| -> Result<bool> {
		let name = dll.get(table + i * 40..table + i * 40 + 8).context("short section table")?;
		// Names over eight characters are "/offset" into the string table.
		let Some(digits) = name.strip_prefix(b"/") else { return Ok(false) };
		let offset: usize = std::str::from_utf8(digits)?.trim_end_matches('\0').parse()?;
		Ok(symbols != 0 && dll.get(strings + offset..).is_some_and(|s| s.starts_with(b".debug_")))
	};
	let debug = (0..count).map(is_debug).collect::<Result<Vec<_>>>()?;
	let Some(first) = debug.iter().position(|d| *d) else {
		return Ok(dll.to_vec());
	};
	if first == 0 || debug[first..].contains(&false) {
		bail!("debug sections are not at the end");
	}
	let last = table + (first - 1) * 40;
	let align = u32_at(optional + 32)?;
	let image = (u32_at(last + 12)? + u32_at(last + 8)?).next_multiple_of(align);
	let cut = u32_at(table + first * 40 + 20)?;
	ensure!(cut >= u32_at(last + 20)? + u32_at(last + 16)?, "unexpected section order");
	let mut out = dll.get(..cut).context("short file")?.to_vec();
	out[pe + 6..pe + 8].copy_from_slice(&u16::try_from(first)?.to_le_bytes());
	out[pe + 12..pe + 20].fill(0);
	out[optional + 56..optional + 60].copy_from_slice(&u32::try_from(image)?.to_le_bytes());
	out[optional + 64..optional + 68].fill(0);
	out[table + first * 40..table + usize::from(u16::try_from(count)?) * 40].fill(0);
	Ok(out)
}
