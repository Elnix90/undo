//! Journal parsing.
//!
//! When the shell hook arms [`libundo`]'s preload shim around a command,
//! the shim records every destructive filesystem operation it intercepts
//! into a journal file, one line per change. Each line has this shape:
//!
//! ```text
//! <op><TAB><field><TAB><field>...
//! ```
//!
//! The operation name comes first, then the fields that describe it
//! (paths, permissions, symlink targets, and so on). Later operations
//! that read this journal only care about this exact text format, which
//! keeps the format stable across tool versions.
//!
//! Paths can contain arbitrary bytes, so before a field is written the
//! shim percent-encodes any byte that is not printable ASCII: control
//! bytes, `%` itself and the `DEL` byte become `%XX` where `XX` is the
//! two-digit uppercase hex code. [`decode`] reverses that transform.
//!
//! The list of known operations is kept small on purpose. Every op is
//! symmetric: `undo` walks the journal newest-first to put files back,
//! while `redo` walks it oldest-first to re-apply the command's effect.
//! Unknown ops from a newer shim are kept verbatim so older tools degrade
//! gracefully instead of crashing on a line they cannot classify.

use crate::colors::{dim, paint};
use owo_colors::Style;

/// A journal operation type, as written by the shim.
///
/// Each variant documents its field layout. The first field is always the
/// path the operation touched.
///
/// - `create`   : path                       -> was created, undo removes it
/// - `unlink`   : path, backup               -> was deleted, undo relinks the backup
/// - `rmlink`   : path, target               -> a symlink was deleted, undo recreates it
/// - `mod`      : path, backup               -> file was rewritten, undo swaps the backup back
/// - `rename`   : old, new, backup|``        -> a file was moved, undo moves it back
/// - `exchange` : a, b                       -> two files swapped names, undo swaps them back
/// - `mkdir`    : path                       -> a directory was created, undo removes it
/// - `rmdir`    : path, mode                 -> a directory was deleted, undo recreates it
/// - `chmod`    : path, old, new             -> permissions changed, undo restores `old`
/// - `lost`     : path, why                  -> no backup could be saved, undo warns
pub mod op {
	pub const CREATE: &str = "create";
	pub const UNLINK: &str = "unlink";
	pub const RMLINK: &str = "rmlink";
	pub const MOD: &str = "mod";
	pub const RENAME: &str = "rename";
	pub const EXCHANGE: &str = "exchange";
	pub const MKDIR: &str = "mkdir";
	pub const RMDIR: &str = "rmdir";
	pub const CHMOD: &str = "chmod";
	pub const LOST: &str = "lost";
}

/// A single op in the journal: an operation name plus its fields.
///
/// Fields are stored as raw `String`s. Paths that the shim percent-encoded
/// are already decoded by the time an [`Entry`] is returned from [`read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
	/// The operation name, one of the `op::` constants.
	pub op: String,
	/// The operation's fields, already percent-decoded.
	pub fields: Vec<String>,
}

impl Entry {
	/// Returns field `i` if present, otherwise an empty string.
	///
	/// Older journals may hold fewer fields than a newer parser expects,
	/// and some ops have optional trailing fields (`rename` stores its
	/// backup path as `-` or nothing). Treating a missing field as empty
	/// makes every call site handle both cases with one helper.
	#[inline]
	pub fn field(&self, i: usize) -> &str {
		self.fields
			.get(i)
			.map(String::as_str)
			.unwrap_or("")
	}

	/// Renders a one-line human-readable description of this entry.
	///
	/// Used by `undo list`, `undo show`, `undo diff` and the confirmation
	/// preview before an apply.
	pub fn describe(&self) -> String {
		let f = |i: usize| self.field(i);
		match self
			.op
			.as_str()
		{
			op::CREATE => format!("{}{}", paint("created   ", Style::new().green()), dim(f(0))),
			op::UNLINK => format!("{}{}", paint("deleted   ", Style::new().red()), dim(f(0))),
			op::RMLINK => format!("{}{} (symlink -> {})", paint("deleted   ", Style::new().red()), dim(f(0)), f(1)),
			op::MOD => format!("{}{}", paint("modified  ", Style::new().yellow()), dim(f(0))),
			op::RENAME => format!("{}{} -> {}", paint("moved     ", Style::new().magenta()), dim(f(0)), f(1)),
			op::EXCHANGE => format!("{}{} <-> {}", paint("swapped   ", Style::new().magenta()), f(0), f(1)),
			op::MKDIR => format!("{}{}/", paint("created   ", Style::new().green()), dim(f(0))),
			op::RMDIR => format!("{}{}/", paint("deleted   ", Style::new().red()), dim(f(0))),
			op::CHMOD => format!("{}{} ({} -> {})", paint("mode      ", Style::new().cyan()), dim(f(0)), f(1), f(2)),
			op::LOST => format!("{}{} (no backup saved)", paint("changed   ", Style::new().yellow()), dim(f(0))),
			// Anything else is from a newer shim. Show it verbatim so the
			// operator can still read what happened.
			other => format!(
				"{} {}",
				other,
				self.fields
					.join(" ")
			),
		}
	}
}

/// Decodes one percent-encoded field back into its raw bytes.
///
/// The shim percent-encodes any byte that is not printable ASCII and the
/// `%` itself (as `%25`), so the decode side can lean on the well-tested
/// `percent-encoding` crate. An unescaped `%` that is not followed by two
/// hex digits is copied verbatim, never mistaken for an escape, which
/// exactly matches how the shim writes fields.
fn decode(s: &str) -> String {
	percent_encoding::percent_decode_str(s)
		.decode_utf8_lossy()
		.into_owned()
}

/// Reads and parses a journal file into an ordered list of entries.
///
/// The order matters: it is the order the shim recorded the changes, and
/// `undo` replays it in reverse while `redo` replays it forwards.
///
/// Lines that do not split into at least two tab-separated parts are
/// dropped. They have no `op` field, so there is nothing coherent to
/// record, and a corrupt tail is better skipped than allowed to abort a
/// restore.
///
/// # Errors
///
/// Returns the underlying I/O error if the journal cannot be opened or
/// read.
pub fn read(path: &std::path::Path) -> std::io::Result<Vec<Entry>> {
	let data = std::fs::read(path)?;
	let mut entries = Vec::new();
	for line in data.split(|&b| b == b'\n') {
		if line.is_empty() {
			continue;
		}
		// Split on the tab separator into raw field bytes.
		let parts: Vec<&[u8]> = line
			.split(|&b| b == b'\t')
			.collect();
		if parts.len() < 2 {
			continue;
		}
		let mut entry = Entry {
			op: decode(&String::from_utf8_lossy(parts[0])),
			fields: Vec::with_capacity(parts.len() - 1),
		};
		for part in &parts[1..] {
			entry
				.fields
				.push(decode(&String::from_utf8_lossy(part)));
		}
		entries.push(entry);
	}
	Ok(entries)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn decodes_simple_percent_encoding() {
		assert_eq!(decode("hello"), "hello");
		assert_eq!(decode("a%20b"), "a b");
		assert_eq!(decode("%25"), "%");
	}

	#[test]
	fn percent_without_hex_is_left_alone() {
		// A literal `%z` is not an escape; only %XX with real hex is.
		assert_eq!(decode("100%"), "100%");
		assert_eq!(decode("%zz"), "%zz");
	}

	#[test]
	fn missing_length_does_not_panic() {
		assert_eq!(decode("%"), "%");
		assert_eq!(decode("%A"), "%A");
	}

	#[test]
	fn parses_a_journal_line() {
		let dir = std::env::temp_dir().join("undo-journal-test");
		std::fs::create_dir_all(&dir).unwrap();
		let path = dir.join("journal");
		std::fs::write(&path, "unlink\t/home/me/a%20b.txt\t/backup/data/48211-1\ncreate\t/home/me/new.txt\n").unwrap();

		let entries = read(&path).unwrap();
		assert_eq!(entries.len(), 2);
		assert_eq!(entries[0].op, "unlink");
		assert_eq!(entries[0].fields, vec!["/home/me/a b.txt", "/backup/data/48211-1"]);
		assert_eq!(entries[1].op, "create");
		assert_eq!(entries[1].describe(), "created   /home/me/new.txt");

		std::fs::remove_dir_all(&dir).unwrap();
	}
}
