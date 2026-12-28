//! UNPackageManager `.unpm-transaction` startup guard (UNPM RELEASE.md).
//!
//! If `.unpm-transaction` exists next to the executable (or checking its presence
//! fails with anything other than `NotFound`), abort startup before touching
//! configuration files or launching engine processes.

use std::io;
use std::path::Path;

pub const TRANSACTION_MARKER: &str = ".unpm-transaction";

#[derive(Debug, PartialEq, Eq)]
pub enum GuardStatus {
	Clear,
	Interrupted,
	CheckFailed(String),
}

pub fn check_dir(exe_dir: &Path) -> GuardStatus {
	let marker = exe_dir.join(TRANSACTION_MARKER);
	match std::fs::symlink_metadata(&marker) {
		Ok(_) => GuardStatus::Interrupted,
		Err(err) if err.kind() == io::ErrorKind::NotFound => GuardStatus::Clear,
		Err(err) => GuardStatus::CheckFailed(format!("{}: {err}", marker.display())),
	}
}

pub fn check_current_exe() -> GuardStatus {
	match std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
		Some(dir) => check_dir(&dir),
		None => GuardStatus::CheckFailed("Unable to resolve executable directory".into()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_clear_and_interrupted_marker() {
		let dir = tempfile::tempdir().unwrap();
		assert_eq!(check_dir(dir.path()), GuardStatus::Clear);
		std::fs::write(dir.path().join(TRANSACTION_MARKER), "tx").unwrap();
		assert_eq!(check_dir(dir.path()), GuardStatus::Interrupted);
		std::fs::remove_file(dir.path().join(TRANSACTION_MARKER)).unwrap();
		assert_eq!(check_dir(dir.path()), GuardStatus::Clear);
	}
}
