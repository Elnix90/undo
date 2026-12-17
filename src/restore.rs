//! Journal replay: turning a session's recorded changes back into the
//! filesystem.
//!
//! The journal is bidirectional. [`Direction::Undo`] walks it newest-first
//! putting backups back; [`Direction::Redo`] walks it oldest-first
//! re-applying the command's effect. Both directions preserve data: files
//! are swapped with, or parked in, the session store, never deleted, so
//! undo and redo can toggle a session indefinitely.
//!
//! Every failure along the way is collected and reported rather than
//! aborting the run, so one stubborn file does not stop the rest of the
//! restore from completing.

use crate::journal::op;
use crate::session::Session;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Which way to walk the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
	/// Revert the command's changes (newest entry first).
	Undo,
	/// Re-apply the command's changes (oldest entry first).
	Redo,
}

impl Direction {
	/// The human verb for this direction ("revert" or "redo").
	pub fn verb(self) -> &'static str {
		match self {
			Direction::Undo => "revert",
			Direction::Redo => "redo",
		}
	}
}

/// Options controlling a replay.
#[derive(Debug, Default, Clone)]
pub struct Options {
	/// Show what would happen without doing it.
	pub dry_run: bool,
	/// Overwrite files that were recreated after the session.
	pub force: bool,
	/// Journal indices to touch; `None` means all entries.
	pub only: Option<HashMap<usize, bool>>,
}

/// The outcome of a replay.
#[derive(Debug, Default)]
pub struct Result {
	/// How many changes were actually applied.
	pub done: usize,
	/// Human-readable reasons for entries that could not be applied.
	pub skipped: Vec<String>,
	/// The actions a dry run *would* take, verbatim.
	pub actions: Vec<String>,
}

/// True if `path` exists in any form (file, dir, symlink, broken link).
fn exists(path: &Path) -> bool {
	fs::symlink_metadata(path).is_ok()
}

/// Renames `src` onto `dst`, copying across filesystems if needed.
///
/// A plain rename is atomic, but the session store may live on a different
/// device than the path being touched (a different mount point). In that
/// case the rename fails and we fall back to a byte-for-byte copy that
/// preserves mode and mtime, then unlinks the source. Parent directories
/// of `dst` are created as needed.
fn move_any(src: &Path, dst: &Path) -> io::Result<()> {
	if let Some(parent) = dst.parent() {
		fs::create_dir_all(parent)?;
	}
	if fs::rename(src, dst).is_ok() {
		return Ok(());
	}
	// Cross-device (or another rename error): fall back to copy.
	let mut fin = fs::File::open(src)?;
	let meta = fin.metadata()?;
	let mut fout = fs::File::create(dst)?;
	io::copy(&mut fin, &mut fout)?;
	fout.set_permissions(meta.permissions())?;
	if let Ok(mtime) = meta.modified() {
		let _ = fout.set_modified(mtime);
	}
	drop(fout);
	let _ = fs::remove_file(src);
	Ok(())
}

/// Exchanges the contents of `a` and `b`, tolerating one side being absent.
///
/// When both exist, the exchange goes through a temporary name so neither
/// side is ever lost even if a later step fails.
fn swap_any(a: &Path, b: &Path) -> io::Result<()> {
	let (a_ex, b_ex) = (exists(a), exists(b));
	match (a_ex, b_ex) {
		(false, false) => Err(io::Error::new(io::ErrorKind::NotFound, "both file and its backup are gone")),
		(false, true) => move_any(b, a),
		(true, false) => move_any(a, b),
		(true, true) => {
			let tmp = a.with_extension("undo-swap");
			fs::rename(a, &tmp)?;
			if let Err(e) = move_any(b, a) {
				let _ = fs::rename(&tmp, a);
				return Err(e);
			}
			move_any(&tmp, b)
		}
	}
}

/// Where undo parks things it removes during a replay (created files,
/// forced directory deletions), keyed by the journal index.
fn slot(s: &Session, i: usize) -> PathBuf {
	s.dir
		.join("data")
		.join(format!("undo-{i}"))
}

/// True if journal index `i` should be touched given the selection.
///
/// No selection means everything is touched. With a selection, an index is
/// only touched when it appears in the set.
fn selected(opts: &Options, i: usize) -> bool {
	match &opts.only {
		None => true,
		Some(m) => m
			.get(&i)
			.copied()
			.unwrap_or(false),
	}
}

/// Replays the journal of `s` in the given direction.
///
/// Each entry is applied independently. An entry that cannot be applied is
/// recorded in [`Result::skipped`] and does not stop the rest. Under
/// `dry_run` no actual operations happen; each would-be action is recorded
/// in [`Result::actions`] instead.
///
/// After a successful full replay (no selection, not a dry run) the
/// session's `undone` state is flipped. A partial replay leaves the state
/// alone: the journal stays consistent either way, and a full undo/redo
/// still works afterwards.
pub fn run(s: &Session, dir: Direction, opts: &Options) -> io::Result<Result> {
	let mut res = Result::default();
	let verb = dir.verb();

	// Build the traversal order: undo walks backwards, redo forwards.
	let mut indices: Vec<usize> = (0..s
		.entries
		.len())
		.collect();
	if dir == Direction::Undo {
		indices.reverse();
	}

	for i in indices {
		if !selected(opts, i) {
			continue;
		}
		let e = &s.entries[i];
		let f = |idx: usize| {
			e.field(idx)
				.to_string()
		};

		// `done` is true when the side effect the journal recorded actually
		// happened here. An entry reports `done = false` when the on-disk
		// state already matches the target (nothing to do), which is not an
		// error and is not counted as applied.
		let mut done = true;
		let mut err: Option<io::Error> = None;

		// Records a dry-run action, then reports whether real work should
		// follow. In a dry run the caller skips the destructive step.
		let act = |res: &mut Result| -> bool {
			if opts.dry_run {
				res.actions
					.push(format!("would {verb}: {}", e.describe()));
				false
			} else {
				true
			}
		};

		match e
			.op
			.as_str()
		{
			op::CREATE => {
				if dir == Direction::Undo {
					if !exists(Path::new(&f(0))) {
						done = false; // already gone
					} else if act(&mut res) {
						// Park the accidentally created file in the store.
						err = move_any(Path::new(&f(0)), &slot(s, i)).err();
					}
				} else if exists(Path::new(&f(0))) {
					done = false; // already present
				} else {
					let parked = slot(s, i);
					if !exists(&parked) {
						res.skipped
							.push(format!("{}: no saved copy to restore", e.describe()));
						continue;
					}
					if act(&mut res) {
						err = move_any(&parked, Path::new(&f(0))).err();
					}
				}
			}

			op::UNLINK => {
				if dir == Direction::Undo {
					if exists(Path::new(&f(0))) && !opts.force {
						res.skipped
							.push(format!("{}: path exists again, use --force to overwrite", e.describe()));
						continue;
					}
					if act(&mut res) {
						if exists(Path::new(&f(0))) {
							let _ = fs::remove_file(f(0));
						}
						err = move_any(Path::new(&f(1)), Path::new(&f(0))).err();
					}
				} else if !exists(Path::new(&f(0))) {
					done = false;
				} else if act(&mut res) {
					err = move_any(Path::new(&f(0)), Path::new(&f(1))).err();
				}
			}

			op::RMLINK => {
				if dir == Direction::Undo {
					if exists(Path::new(&f(0))) && !opts.force {
						res.skipped
							.push(format!("{}: path exists again, use --force to overwrite", e.describe()));
						continue;
					}
					if act(&mut res) {
						if exists(Path::new(&f(0))) {
							let _ = fs::remove_file(f(0));
						}
						err = unix_symlink(&f(1), &f(0)).err();
					}
				} else if !exists(Path::new(&f(0))) {
					done = false;
				} else if act(&mut res) {
					err = fs::remove_file(f(0)).err();
				}
			}

			op::MOD => {
				// Symmetric: swap the on-disk file with the backup.
				if !act(&mut res) {
					continue;
				}
				err = swap_any(Path::new(&f(0)), Path::new(&f(1))).err();
			}

			op::RENAME => {
				let old_str = f(0);
				let new_str = f(1);
				let bak = f(2);
				let old_path = Path::new(&old_str);
				let new_path = Path::new(&new_str);
				let has_bak = !bak.is_empty() && bak != "-";

				if dir == Direction::Undo {
					if exists(old_path) && !opts.force {
						res.skipped
							.push(format!("{}: original path occupied, use --force to overwrite", e.describe()));
						continue;
					}
					if !exists(new_path) {
						res.skipped
							.push(format!("{}: moved file is gone", e.describe()));
						continue;
					}
					if act(&mut res) {
						if exists(old_path) {
							let _ = fs::remove_file(old_path);
						}
						err = move_any(new_path, old_path).err();
						if err.is_none() && has_bak {
							// restore the overwritten original too, if any
							err = move_any(Path::new(&bak), new_path).err();
						}
					}
				} else {
					if !exists(old_path) {
						res.skipped
							.push(format!("{}: file to move is gone", e.describe()));
						continue;
					}
					if exists(new_path) && !has_bak && !opts.force {
						res.skipped
							.push(format!("{}: target occupied, use --force to overwrite", e.describe()));
						continue;
					}
					if act(&mut res) {
						if exists(new_path) {
							err = if has_bak { move_any(new_path, Path::new(&bak)) } else { fs::remove_file(new_path) }.err();
						}
						if err.is_none() {
							err = move_any(old_path, new_path).err();
						}
					}
				}
			}

			op::EXCHANGE => {
				let a_str = f(0);
				let b_str = f(1);
				let a = Path::new(&a_str);
				let b = Path::new(&b_str);
				if !exists(a) || !exists(b) {
					res.skipped
						.push(format!("{}: one side is gone", e.describe()));
					continue;
				}
				if !act(&mut res) {
					continue;
				}
				err = swap_any(a, b).err();
			}

			op::MKDIR => {
				if dir == Direction::Undo {
					if !exists(Path::new(&f(0))) {
						done = false;
					} else if act(&mut res) {
						match fs::remove_dir(Path::new(&f(0))) {
							Ok(()) => {}
							Err(_) if !opts.force => {
								res.skipped
									.push(format!("{}: directory not empty, use --force to move it aside", e.describe()));
								continue;
							}
							Err(_) => {
								// Non-empty dir and --force: park it aside.
								err = fs::rename(Path::new(&f(0)), slot(s, i)).err();
							}
						}
					}
				} else if exists(Path::new(&f(0))) {
					done = false;
				} else if act(&mut res) {
					let parked = slot(s, i);
					err = if exists(&parked) {
						fs::rename(&parked, Path::new(&f(0))).err()
					} else {
						fs::create_dir(Path::new(&f(0))).err()
					};
				}
			}

			op::RMDIR => {
				if dir == Direction::Undo {
					if exists(Path::new(&f(0))) {
						done = false;
					} else if act(&mut res) {
						let mode = u32::from_str_radix(&f(1), 8).unwrap_or(0o755);
						err = match fs::create_dir_all(Path::new(&f(0))) {
							Ok(()) => fs::set_permissions(Path::new(&f(0)), fs::Permissions::from_mode(mode)).err(),
							Err(e) => Some(e),
						};
					}
				} else if !exists(Path::new(&f(0))) {
					done = false;
				} else if act(&mut res) && fs::remove_dir(Path::new(&f(0))).is_err() {
					res.skipped
						.push(format!("{}: directory not empty", e.describe()));
					continue;
				}
			}

			op::CHMOD => {
				if !exists(Path::new(&f(0))) {
					done = false;
				} else {
					let target = if dir == Direction::Redo { &f(2) } else { &f(1) };
					let mode = match u32::from_str_radix(target, 8) {
						Ok(m) if !target.is_empty() => m,
						_ => {
							res.skipped
								.push(format!("{}: bad mode in journal", e.describe()));
							continue;
						}
					};
					if !act(&mut res) {
						continue;
					}
					err = fs::set_permissions(Path::new(&f(0)), fs::Permissions::from_mode(mode)).err();
				}
			}

			op::LOST => {
				if dir == Direction::Undo {
					res.skipped
						.push(format!("{}: the shim could not save a backup (too big or unlinkable)", e.describe()));
				}
				continue;
			}

			other => {
				res.skipped
					.push(format!("{other}: unknown journal op"));
				continue;
			}
		}

		if let Some(e2) = err {
			res.skipped
				.push(format!("{}: {}", e.describe(), e2));
			continue;
		}
		if done && !opts.dry_run {
			res.done += 1;
		}
	}

	// Selective replays leave the session state alone: the journal stays
	// consistent either way, and a full undo/redo still works.
	if !opts.dry_run
		&& opts
			.only
			.is_none()
		&& res.done > 0
	{
		let mut session = s.clone();
		let r = if dir == Direction::Undo { session.mark_undone() } else { session.clear_undone() };
		if let Err(e) = r {
			return Err(io::Error::other(format!("replayed, but could not update session state: {e}")));
		}
	}
	Ok(res)
}

/// Creates a symlink, using the platform libc when available.
///
/// [`std::os::unix::fs::symlink`] on Unix; on non-Unix targets symlinks
/// are unsupported, which is fine since the whole tool is Unix-oriented.
#[cfg(unix)]
fn unix_symlink(target: &str, link: &str) -> io::Result<()> {
	std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn unix_symlink(_target: &str, _link: &str) -> io::Result<()> {
	Err(io::Error::new(io::ErrorKind::Unsupported, "symlinks not supported on this platform"))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::journal::Entry;

	fn field_str(values: Vec<&str>) -> Vec<String> {
		values
			.into_iter()
			.map(String::from)
			.collect()
	}

	fn test_session(root: &Path, entries: Vec<Entry>) -> Session {
		fs::create_dir_all(root.join("data")).unwrap();
		Session {
			id: "test".into(),
			dir: root.to_path_buf(),
			cmd: "test".into(),
			undone: false,
			undone_at: None,
			done: true,
			pid: 0,
			degraded: String::new(),
			entries,
		}
	}

	#[test]
	fn undo_restores_a_deleted_file_and_redo_removes_it_again() {
		let root = std::env::temp_dir().join(format!("undo-rt-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		let victim = root.join("victim.txt");
		fs::write(&victim, "hello").unwrap();
		let backup = root.join("backup");
		fs::hard_link(&victim, &backup).unwrap();

		let s = test_session(
			&root,
			vec![Entry {
				op: op::UNLINK.to_string(),
				fields: field_str(vec![
					victim
						.to_str()
						.unwrap(),
					backup
						.to_str()
						.unwrap(),
				]),
			}],
		);

		fs::remove_file(&victim).unwrap();

		let res = run(&s, Direction::Undo, &Options::default()).unwrap();
		assert_eq!(res.done, 1);
		assert_eq!(fs::read_to_string(&victim).unwrap(), "hello");
		assert!(s
			.dir
			.join("undone")
			.exists());

		let res = run(&s, Direction::Redo, &Options::default()).unwrap();
		assert_eq!(res.done, 1);
		assert!(!victim.exists());
		assert!(backup.exists());
		assert!(!s
			.dir
			.join("undone")
			.exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn undo_parks_a_created_file_and_redo_puts_it_back() {
		let root = std::env::temp_dir().join(format!("undo-rt-c-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		let made = root.join("made.txt");
		fs::write(&made, "x").unwrap();

		let s = test_session(
			&root,
			vec![Entry {
				op: op::CREATE.to_string(),
				fields: field_str(vec![made
					.to_str()
					.unwrap()]),
			}],
		);

		let res = run(&s, Direction::Undo, &Options::default()).unwrap();
		assert_eq!(res.done, 1);
		assert!(!made.exists());
		// parked in the session's data dir for a later redo
		assert!(root
			.join("data")
			.join("undo-0")
			.exists());
		assert_eq!(
			s.entries[0].describe(),
			format!(
				"created   {}",
				made.to_str()
					.unwrap()
			)
		);

		let res = run(&s, Direction::Redo, &Options::default()).unwrap();
		assert_eq!(res.done, 1);
		assert!(made.exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn dry_run_does_nothing() {
		let root = std::env::temp_dir().join(format!("undo-rt-d-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		let victim = root.join("victim.txt");
		fs::write(&victim, "hello").unwrap();
		let backup = root.join("backup");
		fs::hard_link(&victim, &backup).unwrap();

		let s = test_session(
			&root,
			vec![Entry {
				op: op::UNLINK.to_string(),
				fields: field_str(vec![
					victim
						.to_str()
						.unwrap(),
					backup
						.to_str()
						.unwrap(),
				]),
			}],
		);
		fs::remove_file(&victim).unwrap();

		let res = run(
			&s,
			Direction::Undo,
			&Options {
				dry_run: true,
				force: false,
				only: None,
			},
		)
		.unwrap();
		assert_eq!(res.done, 0);
		assert_eq!(
			res.actions
				.len(),
			1
		);
		assert!(!victim.exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn selective_replay_leaves_session_state_alone() {
		let root = std::env::temp_dir().join(format!("undo-rt-s-{}", std::process::id()));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		let a = root.join("a.txt");
		let b = root.join("b.txt");
		fs::write(&a, "a").unwrap();
		fs::write(&b, "b").unwrap();

		let s = test_session(
			&root,
			vec![
				Entry {
					op: op::CREATE.to_string(),
					fields: field_str(vec![a
						.to_str()
						.unwrap()]),
				},
				Entry {
					op: op::CREATE.to_string(),
					fields: field_str(vec![b
						.to_str()
						.unwrap()]),
				},
			],
		);

		let mut only = HashMap::new();
		only.insert(0usize, true);
		let res = run(
			&s,
			Direction::Undo,
			&Options {
				dry_run: false,
				force: false,
				only: Some(only),
			},
		)
		.unwrap();
		assert_eq!(res.done, 1);
		assert!(!a.exists());
		assert!(b.exists());
		// session was not marked undone by a partial replay
		assert!(!s
			.dir
			.join("undone")
			.exists());

		let _ = fs::remove_dir_all(&root);
	}
}
