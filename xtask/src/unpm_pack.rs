//! Offline packaging for UNPM `package-schema = 2`.
//!
//! The three native apps share the manager pins. Archive limits and legacy window guards vary.
//! Nothing here downloads, publishes or tags.

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use unpm_build::{Manager, Package};

/// The official UNPM release that goes into every package. Update the version and all three hashes together.
const MANAGER_VERSION: &str = "2.10.0";
const MANAGER_ZIP: &str = "46c800ff33f24151ac3ddf518a77950ea0060b42e5c9739fc1aa02c93d44afac";
const MANAGER_NOTICES: &str = "af064154e3427b5f6957478df3014fc48ac6c85009321160941d04f5e412029b";
const MANAGER_EXE: &str = "8c9d48268dd68e49c8d6e9a02e3680c4acc40c2b0c6bba11c07ecf133015a27e";
/// Above 128 MiB the bundled UNPM must be 2.7.0 or later.
const LIMIT: u64 = 2048 * 1024 * 1024;

pub struct App<'a> {
	pub id: &'a str,
	pub repository: &'a str,
	/// Programs and data: name in the package, source file.
	pub files: Vec<(&'a str, PathBuf)>,
	/// Documents and their pictures: name in the package, path in the repository.
	pub docs: &'a [(&'a str, &'a str)],
	/// Folders of the packages whose dependencies are listed in the notices.
	pub projects: &'a [&'a str],
	/// Notices prepared elsewhere, placed in front.
	pub notices: Vec<PathBuf>,
}

pub struct Options {
	pub target: PathBuf,
	pub out: PathBuf,
	pub version: semver::Version,
	pub skip_build: bool,
	manager_zip: PathBuf,
	rehearsal: bool,
}

pub const USAGE: &str = "make-unpm-package --manager-zip <un-packagemanager-2.10.0-windows-x86_64.zip> [--version X.Y.Z] [--rehearsal] [--skip-build] [--target-dir DIR] [--output-dir DIR]";

impl Options {
	pub fn parse(repo: &Path, version: &str, args: Vec<OsString>) -> Result<Self> {
		let mut o = Self {
			target: "target/review/unpm".into(),
			out: "target/review/unpm-dist".into(),
			version: version.parse()?,
			skip_build: false,
			manager_zip: std::env::var_os("UNPM_MANAGER_ZIP").map(PathBuf::from).unwrap_or_default(),
			rehearsal: false,
		};
		let mut args = args.into_iter();
		while let Some(flag) = args.next() {
			let flag = flag.to_string_lossy().into_owned();
			let mut value = || args.next().with_context(|| format!("{flag} needs a value"));
			match flag.as_str() {
				"--manager-zip" => o.manager_zip = value()?.into(),
				"--target-dir" => o.target = value()?.into(),
				"--output-dir" => o.out = value()?.into(),
				"--version" => o.version = value()?.to_string_lossy().parse()?,
				"--skip-build" => o.skip_build = true,
				"--rehearsal" => o.rehearsal = true,
				_ => bail!("unknown flag {flag}\nusage: {USAGE}"),
			}
		}
		ensure!(o.manager_zip.is_file(), "UNPM {MANAGER_VERSION} ZIP not found\nusage: {USAGE}");
		(o.target, o.out) = (repo.join(o.target), repo.join(o.out));
		if o.rehearsal {
			o.out = o.out.join("rehearsal");
		} else {
			let tag = Command::new("git")
				.current_dir(repo)
				.args(["tag", "--list", &o.version.to_string()])
				.output()?;
			ensure!(tag.status.success(), "git tag failed");
			ensure!(
				tag.stdout.is_empty(),
				"{} is already published. Raise the version, or pass --rehearsal for a local trial.",
				o.version
			);
		}
		Ok(o)
	}

	/// A program built into `target`.
	pub fn program(&self, name: &str) -> PathBuf {
		self.target.join("release").join(name)
	}
}

/// `cargo build` for shipped programs.
pub fn cargo(repo: &Path, id: &str, target: &Path, opt_level: &str) -> Result<Command> {
	let mut c = Command::new("cargo");
	c.current_dir(repo)
		.args(["build", "--release", "--locked", "--target-dir"])
		.arg(target);
	portable(&mut c, repo, id)?;
	c.env("CARGO_PROFILE_RELEASE_STRIP", "symbols")
		.env("CARGO_PROFILE_RELEASE_OPT_LEVEL", opt_level)
		.env("CARGO_PROFILE_RELEASE_LTO", "thin")
		.env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
	Ok(c)
}

/// Keep the builder's folder names out of the compiled programs, and the C runtime in them,
/// so that they start on a PC without the Visual C++ Redistributable.
pub fn portable(command: &mut Command, repo: &Path, id: &str) -> Result<()> {
	let home = home()?;
	let mut flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
	if !flags.is_empty() {
		flags.push('\x1f');
	}
	flags += "-Ctarget-feature=+crt-static";
	for (from, to) in [(home.as_path(), "/build".to_owned()), (repo, format!("/src/{id}"))] {
		flags += &format!("\x1f--remap-path-prefix={}={to}", from.display());
	}
	command
		.env("CARGO_ENCODED_RUSTFLAGS", flags)
		// C and C++ dependencies put __FILE__ into their messages.
		.env("CL", format!("/d1trimfile:{}\\", home.display()));
	Ok(())
}

pub fn run(command: &mut Command) -> Result<()> {
	let status = command.status().with_context(|| format!("start {command:?}"))?;
	ensure!(status.success(), "{command:?} failed with {status}");
	Ok(())
}

pub fn package(repo: &Path, app: &App<'_>, o: &Options) -> Result<PathBuf> {
	let work = tempfile::tempdir()?;
	let stage = work.path().join("stage");
	fs::create_dir(&stage)?;
	for (name, from) in &app.files {
		fs::copy(from, stage.join(name)).with_context(|| format!("copy {}", from.display()))?;
	}
	for (name, from) in app.docs {
		let from = repo.join(from);
		if name.ends_with(".md") {
			let text = fs::read_to_string(&from).with_context(|| from.display().to_string())?;
			fs::write(stage.join(name), flat_links(repo, app, &o.version, &from, &text)?)?;
		} else {
			fs::copy(&from, stage.join(name)).with_context(|| format!("copy {}", from.display()))?;
		}
	}
	let (exe, unpm_notices) = manager(&o.manager_zip)?;
	fs::write(stage.join("THIRD_PARTY_NOTICES.md"), notices(repo, app, &unpm_notices)?)?;
	let manager_exe = work.path().join("un-packagemanager.exe");
	fs::write(&manager_exe, &exe)?;

	let names = app.files.iter().map(|f| f.0).chain(app.docs.iter().map(|d| d.0));
	let names: Vec<&str> = names.chain(["THIRD_PARTY_NOTICES.md"]).collect();
	catalog(repo, &names)?;
	let mut total = exe.len() as u64;
	for name in &names {
		let data = fs::read(stage.join(name))?;
		no_personal_path(name, &data)?;
		no_vc_runtime(name, &data)?;
		total += data.len() as u64;
		println!("  {name:32} {:>9.2} MiB", data.len() as f64 / 1048576.);
	}
	println!(
		"  {:32} {:>9.2} MiB of {}",
		"total with UNPM",
		total as f64 / 1048576.,
		LIMIT / 1048576
	);

	fs::create_dir_all(&o.out)?;
	let zip = o.out.join(format!("{}-{}-windows-x86_64.zip", app.id, o.version));
	if zip.exists() {
		fs::remove_file(&zip)?;
	}
	let made = Package {
		id: app.id,
		repository: app.repository,
		version: o.version.clone(),
		target: "x86_64-pc-windows-msvc",
		files: &names,
		manager: Manager {
			exe: &manager_exe,
			version: MANAGER_VERSION.parse()?,
			sha256: MANAGER_EXE,
		},
	}
	.build(&stage, &o.out)?;
	let note = if o.rehearsal {
		"local rehearsal, do not publish"
	} else {
		"not published"
	};
	println!("{}\nSHA-256 {}\nTag {} ({note})", made.path.display(), made.sha256, made.tag);
	Ok(made.path)
}

/// The older packaging commands still build the window that came before this one.
pub fn previous_window(mut args: Vec<OsString>) -> Result<Vec<OsString>> {
	let count = args.len();
	args.retain(|a| a != "--previous-window");
	ensure!(
		args.len() < count,
		"this packages the previous window. Use make-unpm-package, or add --previous-window if you really need it."
	);
	Ok(args)
}

fn home() -> Result<PathBuf> {
	std::env::home_dir().context("home folder not found")
}

pub fn sha256(data: &[u8]) -> String {
	Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn manager(zip: &Path) -> Result<(Vec<u8>, String)> {
	ensure!(
		sha256(&fs::read(zip)?) == MANAGER_ZIP,
		"expected the official UNPM {MANAGER_VERSION} Windows ZIP"
	);
	let mut zip = zip::ZipArchive::new(fs::File::open(zip)?)?;
	let mut exe = Vec::new();
	zip.by_name("un-packagemanager.exe")?.read_to_end(&mut exe)?;
	ensure!(sha256(&exe) == MANAGER_EXE, "unexpected UNPM program");
	let mut text = String::new();
	zip.by_name("UNPM-NOTICES.md")?.read_to_string(&mut text)?;
	ensure!(sha256(text.as_bytes()) == MANAGER_NOTICES, "unexpected UNPM notices");
	Ok((exe, text))
}

/// The catalogue entry and its pictures must describe exactly this package.
fn catalog(repo: &Path, names: &[&str]) -> Result<()> {
	let raw: toml::Table = toml::from_str(&fs::read_to_string(repo.join("unpm-catalog.toml"))?)?;
	let files = raw["platform"]["windows-x86_64"]["files"].as_array().context("catalogue files")?;
	let listed: BTreeSet<&str> = files.iter().filter_map(toml::Value::as_str).collect();
	let staged: BTreeSet<&str> = names.iter().copied().collect();
	ensure!(listed == staged, "unpm-catalog.toml lists {listed:?}, the package has {staged:?}");
	verify_media(repo, &raw)
}

fn verify_media(repo: &Path, raw: &toml::Table) -> Result<()> {
	for m in raw["media"].as_array().context("catalogue media")? {
		let path = m["path"].as_str().context("media path")?;
		ensure!(
			m["sha256"].as_str() == Some(&sha256(&fs::read(repo.join(path))?)),
			"{path} changed; update its sha256 in unpm-catalog.toml"
		);
	}
	Ok(())
}

/// Refuse a program that needs the Visual C++ Redistributable.
fn no_vc_runtime(name: &str, data: &[u8]) -> Result<()> {
	if name.ends_with(".exe") {
		let text = data.to_ascii_lowercase();
		for dll in ["vcruntime140", "msvcp140"] {
			ensure!(
				!text.windows(dll.len()).any(|w| w == dll.as_bytes()),
				"{name} needs {dll}.dll, which not every PC has"
			);
		}
	}
	Ok(())
}

/// Refuse to ship the builder's folder names, in UTF-8 or UTF-16.
fn no_personal_path(name: &str, data: &[u8]) -> Result<()> {
	let plain =
		|d: &mut dyn Iterator<Item = u8>| -> Vec<u8> { d.map(|b| if b == b'\\' { b'/' } else { b.to_ascii_lowercase() }).collect() };
	let needle = plain(&mut home()?.to_string_lossy().bytes());
	for text in [
		plain(&mut data.iter().copied()),
		plain(&mut data.iter().copied().filter(|b| *b != 0)),
	] {
		if let Some(at) = text.windows(needle.len()).position(|w| w == needle) {
			let found = String::from_utf8_lossy(&text[at..text.len().min(at + 120)]).into_owned();
			bail!("{name} contains a personal path: {found}");
		}
	}
	Ok(())
}

/// A package has no folders: point links at the files beside the document, and the rest at the tag.
fn flat_links(repo: &Path, app: &App<'_>, version: &semver::Version, doc: &Path, text: &str) -> Result<String> {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some((at, end)) = [("](", ')'), ("src=\"", '"')]
		.into_iter()
		.filter_map(|(open, close)| rest.find(open).map(|i| (i + open.len(), close)))
		.min_by_key(|(at, _)| *at)
	{
		out.push_str(&rest[..at]);
		rest = &rest[at..];
		let link = &rest[..rest.find(end).context("unfinished link")?];
		rest = &rest[link.len()..];
		let (path, fragment) = link.find('#').map_or((link, ""), |i| link.split_at(i));
		if path.is_empty() || path.contains(':') {
			out.push_str(link);
			continue;
		}
		let mut full = doc.parent().context("document folder")?.to_path_buf();
		for part in Path::new(path).components() {
			match part {
				Component::ParentDir => {
					full.pop();
				}
				Component::Normal(name) => full.push(name),
				Component::CurDir => {}
				_ => bail!("unexpected link {link}"),
			}
		}
		ensure!(full.exists(), "{} links to a missing file: {link}", doc.display());
		let inside = full.strip_prefix(repo)?.to_string_lossy().replace('\\', "/");
		if let Some((flat, _)) = app.docs.iter().find(|(_, from)| *from == inside) {
			out.push_str(flat);
		} else if inside == "LICENSE" || inside == "THIRD_PARTY_NOTICES.md" {
			out.push_str(&inside);
		} else {
			let kind = if inside.ends_with(".png") { "raw" } else { "blob" };
			out.push_str(&format!("https://github.com/{}/{kind}/{version}/{inside}", app.repository));
		}
		out.push_str(fragment);
	}
	out.push_str(rest);
	Ok(out)
}

/// Every dependency with its full licence text. Identical texts appear once.
fn notices(repo: &Path, app: &App<'_>, unpm: &str) -> Result<String> {
	let mut scan = Command::new("extrude-licenses");
	scan.current_dir(repo)
		.args(["--target", "x86_64-pc-windows-msvc", "--frozen", "--dedup", "-P", "json"]);
	for project in app.projects {
		scan.arg("-p").arg(repo.join(project));
	}
	let found = scan.output().context("start extrude-licenses (2.1.0 or later)")?;
	ensure!(
		found.status.success(),
		"extrude-licenses: {}",
		String::from_utf8_lossy(&found.stderr)
	);
	let records: Vec<Value> = serde_json::from_slice(&found.stdout)?;
	ensure!(!records.is_empty(), "no dependencies found");

	let field = |r: &Value, key: &str| r[key].as_str().unwrap_or_default().trim().to_owned();
	let standard = |start: &str| {
		records
			.iter()
			.map(|r| field(r, "license_text"))
			.filter(|t| t.starts_with(start))
			.max_by_key(String::len)
	};
	let mut texts = BTreeMap::<String, Vec<String>>::new();
	for r in &records {
		let (name, license) = (field(r, "name"), field(r, "license"));
		let mut text = field(r, "license_text");
		if text.is_empty() {
			let holder = Some(field(r, "authors"))
				.filter(|a| !a.is_empty())
				.unwrap_or_else(|| format!("the {name} authors"));
			// The crate states its licence but ships no text of it.
			text = if license.contains("Apache-2.0") {
				standard("Apache License").context("no Apache-2.0 text")?
			} else if license.contains("MIT") {
				format!("Copyright (c) {holder}\n\n{MIT}")
			} else if license.contains("BSD-3-Clause") {
				format!("Copyright (c) {holder}\n\n{BSD3}")
			} else if license.contains("BSL-1.0") {
				standard("Boost Software License").context("no BSL-1.0 text")?
			} else if license.contains("MPL-2.0") {
				standard("Mozilla Public License").context("no MPL-2.0 text")?
			} else if license.contains("CC0-1.0") {
				"The author has dedicated this work to the public domain under CC0 1.0 Universal.\nhttps://creativecommons.org/publicdomain/zero/1.0/legalcode".to_owned()
			} else {
				bail!("{name} has no licence text ({license})");
			};
		}
		ensure!(
			!license.contains("GPL") || license.contains(" OR "),
			"{name} needs a licence review: {license}"
		);
		let license = if license.is_empty() { "see text".to_owned() } else { license };
		texts.entry(text.replace("\r\n", "\n")).or_default().push(format!(
			"- {name} {} ({license}) {}",
			field(r, "version"),
			field(r, "repository")
		));
	}

	let mut out = String::from("# Third-Party Notices\n\n");
	for path in &app.notices {
		let text = fs::read_to_string(repo.join(path)).with_context(|| path.display().to_string())?;
		out += &format!("{}\n\n---\n\n", text.trim().replace("\r\n", "\n"));
	}
	out += "# Rust dependencies\n\nThe source of each package, including those under MPL-2.0, is available from https://crates.io.\n\n";
	for (text, users) in &texts {
		out += &format!("{}\n\n```text\n{text}\n```\n\n", users.join("\n"));
	}
	out += &format!("---\n\n# Bundled UNPackageManager {MANAGER_VERSION}\n\n{}\n", unpm.trim());
	Ok(out)
}

const MIT: &str = "Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.";
const BSD3: &str = "Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:\n\n1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.\n\n2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.\n\n3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.\n\nTHIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS \"AS IS\" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.";

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	#[ignore = "requires the official Windows ZIP in UNPM_MANAGER_ZIP"]
	fn official_manager_and_notices_match() {
		let path = PathBuf::from(std::env::var_os("UNPM_MANAGER_ZIP").expect("set UNPM_MANAGER_ZIP"));
		let (_, text) = manager(&path).unwrap();
		assert!(!text.trim().is_empty());
	}

	#[test]
	fn catalog_media_matches_the_checkout() {
		let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
		let raw = toml::from_str(&fs::read_to_string(repo.join("unpm-catalog.toml")).unwrap()).unwrap();
		verify_media(&repo, &raw).unwrap();
	}

	#[test]
	fn links_work_without_folders() {
		let root = tempfile::tempdir().unwrap();
		let repo = root.path();
		for path in [
			"docs/images/a.png",
			"docs/manual.ja.md",
			"docs/more.md",
			"README.md",
			"assets/logo.png",
		] {
			let path = repo.join(path);
			fs::create_dir_all(path.parent().unwrap()).unwrap();
			fs::write(path, "").unwrap();
		}
		let app = App {
			id: "demo",
			repository: "owner/demo",
			files: Vec::new(),
			docs: &[
				("README.md", "README.md"),
				("manual.ja.md", "docs/manual.ja.md"),
				("a.png", "docs/images/a.png"),
			],
			projects: &[],
			notices: Vec::new(),
		};
		let flat = |doc: &str, text: &str| flat_links(repo, &app, &"1.2.0".parse().unwrap(), &repo.join(doc), text);
		assert_eq!(
			flat("docs/manual.ja.md", "![x](images/a.png) [r](../README.md#top) [w](https://a.b/c)").unwrap(),
			"![x](a.png) [r](README.md#top) [w](https://a.b/c)"
		);
		assert_eq!(
			flat("README.md", "<img src=\"assets/logo.png\"> [m](docs/more.md)").unwrap(),
			"<img src=\"https://github.com/owner/demo/raw/1.2.0/assets/logo.png\"> [m](https://github.com/owner/demo/blob/1.2.0/docs/more.md)"
		);
		assert!(flat("README.md", "[gone](docs/none.md)").is_err());
	}

	#[test]
	fn personal_paths_are_refused_in_both_encodings() {
		let path = home().unwrap().join("secret.rs").to_string_lossy().into_owned();
		assert!(no_personal_path("a.exe", path.as_bytes()).is_err());
		let wide: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
		assert!(no_personal_path("a.exe", &wide).is_err());
		assert!(no_personal_path("a.exe", b"/build/registry/lib.rs").is_ok());
	}

	#[test]
	fn a_program_must_not_need_the_vc_runtime() {
		assert!(no_vc_runtime("a.exe", b"..VCRUNTIME140_1.dll..").is_err());
		assert!(no_vc_runtime("a.exe", b"..MSVCP140.dll..").is_err());
		assert!(no_vc_runtime("a.exe", b"..KERNEL32.dll..").is_ok());
		assert!(no_vc_runtime("manual.md", b"VCRUNTIME140.dll").is_ok());
	}
}
