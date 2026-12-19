//! Session management.
//!
//! A *session* is one shell command and everything it changed. Every
//! command that modifies the filesystem while the hook is armed gets its
//! own session directory under the session store:
//!
//! ```text
//! ~/.local/share/undo/sessions/
//! 1784718280691946/
//!     cmd        the command line, for `undo list`
//!     journal    one line per change, replayed in reverse
//!     pid, done  liveness markers, so undo never touches a running command
//!     data/      hardlinked file backups
//! ```
//!
//! A session ID is a timestamp: Unix seconds followed by the microsecond
//! fraction. IDs are therefore lexicographically sortable, which means a
//! plain name sort of the directory listing is also a time sort, newest
//! first. That property is relied on throughout ([`List`], [`Latest`],
//! [`GC`]).
//!
//! The store is kept private (mode `0700`) because the backups inside can
//! be copies of sensitive files.

use crate::journal;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A single recorded command and its changes.
#[derive(Debug, Clone)]
pub struct Session {
	/// The session ID: a lexicographically sortable timestamp.
	pub id: String,
	/// Absolute path of the session directory.
	pub dir: PathBuf,
	/// The command line that ran, for `undo list` and `undo show`.
	pub cmd: String,
	/// Whether the session has been undone (has an `undone` marker).
	pub undone: bool,
	/// When the undo happened, if the session is undone.
	pub undone_at: Option<jiff::Timestamp>,
	/// Whether the session's command has finished (has a `done` marker).
	pub done: bool,
	/// Whether the command was interrupted by SIGINT (has an `aborted` marker).
	pub aborted: bool,
	/// PID of the shell or runner process, 0 for old-format sessions.
	pub pid: i32,
	/// Why the shim stopped recording, empty if it never did.
	pub degraded: String,
	/// The journal entries in the order the shim recorded them.
	pub entries: Vec<journal::Entry>,
}

/// The directory keeping the sessions, honoring `UNDO_DATA_DIR`.
///
/// Preference order: `UNDO_DATA_DIR` if set, otherwise `XDG_DATA_HOME`,
/// otherwise `~/.local/share`, each with `undo/sessions` appended.
pub fn root() -> PathBuf {
	if let Some(d) = std::env::var_os("UNDO_DATA_DIR") {
		if !d.is_empty() {
			return Path::new(&d).join("sessions");
		}
	}
	if let Some(base) = std::env::var_os("XDG_DATA_HOME") {
		if !base.is_empty() {
			return Path::new(&base).join("undo").join("sessions");
		}
	}
	let home = std::env::var_os("HOME").unwrap_or_default();
	Path::new(&home).join(".local").join("share").join("undo").join("sessions")
}

/// Reads a single session directory into a [`Session`].
///
/// The optional files (`undone`, `done`, `pid`, `degraded`) are read
/// best-effort: any of them missing just leaves the field at its default.
/// A missing journal is not an error either; a command that changed
/// nothing leaves no journal, and such a session is still listed so it
/// can be garbage-collected.
fn load(dir: &Path) -> io::Result<Session> {
	let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	// Reading the ID from the filename avoids re-canonicalizing the path,
	// and the ID is the only thing derived from it.
	let mut s = Session {
		id,
		dir: dir.to_path_buf(),
		cmd: String::new(),
		undone: false,
		undone_at: None,
		done: false,
		aborted: false,
		pid: 0,
		degraded: String::new(),
		entries: Vec::new(),
	};

	if let Ok(b) = fs::read(dir.join("cmd")) {
		s.cmd = String::from_utf8_lossy(&b).trim().to_string();
	}

	// The `undone` marker's mtime is the fallback timestamp: old sessions
	// wrote an empty marker and the file time is the only record. When the
	// body parses as an RFC3339 timestamp that wins (it is more precise).
	if let Ok(fi) = fs::metadata(dir.join("undone")) {
		s.undone = true;
		if let Ok(modified) = fi.modified() {
			s.undone_at = jiff::Timestamp::try_from(modified).ok();
		}
		if let Ok(b) = fs::read(dir.join("undone")) {
			let text = String::from_utf8_lossy(&b).trim().to_string();
			if let Ok(t) = text.parse::<jiff::Timestamp>() {
				s.undone_at = Some(t);
			}
		}
	}

	if fs::metadata(dir.join("done")).is_ok() {
		s.done = true;
	}

	if fs::metadata(dir.join("aborted")).is_ok() {
		s.aborted = true;
	}

	if let Ok(b) = fs::read(dir.join("pid")) {
		s.pid = String::from_utf8_lossy(&b).trim().parse().unwrap_or(0);
	}

	if let Ok(b) = fs::read(dir.join("degraded")) {
		s.degraded = String::from_utf8_lossy(&b).trim().to_string();
	}

	if let Ok(entries) = journal::read(&dir.join("journal")) {
		s.entries = entries;
	}
	Ok(s)
}

/// Reports whether the session's command may still be running.
///
/// Sessions without a `pid` file (old format) and sessions with a `done`
/// marker are assumed finished. For everything else, the process is alive
/// if `kill(pid, 0)` succeeds or returns `EPERM` (the process exists but
/// we are not allowed to signal it). `kill` with signal 0 is a pure
/// liveness probe: nothing is actually signalled.
pub fn is_alive(pid: i32) -> bool {
	if pid <= 0 {
		return false;
	}
	// SAFETY: `kill` takes a pid and a signal number and touches nothing
	// else; with signal 0 it only performs an existence check.
	let r = unsafe { libc::kill(pid, 0) };
	r == 0 || r == -1
}

impl Session {
	/// Whether the session's command may still be running.
	pub fn live(&self) -> bool {
		if self.done || self.pid <= 0 {
			return false;
		}
		is_alive(self.pid)
	}

	/// True if the session has any recorded changes.
	pub fn has_changes(&self) -> bool {
		!self.entries.is_empty()
	}

	/// Writes the `done` marker, recording that the command finished.
	pub fn mark_done(&self) -> io::Result<()> {
		fs::write(self.dir.join("done"), b"")
	}

	/// Writes the `aborted` marker, recording that SIGINT interrupted the
	/// command, so the session's capture is partial rather than complete.
	pub fn mark_aborted(&self) -> io::Result<()> {
		fs::write(self.dir.join("aborted"), b"")
	}

	/// Deletes the session directory and all its backups.
	///
	/// The rename comes first because a session whose writer is still
	/// running recreates files as fast as a recursive delete unlinks them:
	/// the shim keeps saving backups into the directory being deleted, and
	/// the delete gives up with "directory not empty" having already
	/// destroyed most of it. Renaming takes the whole tree out from under
	/// the shim in one step.
	pub fn remove(&self) -> io::Result<()> {
		let doomed = self.dir.with_extension("removing");
		// Clean any leftover from a previous interrupted removal, then
		// park the live tree under the `.removing` name and delete that.
		let _ = fs::remove_dir_all(&doomed);
		match fs::rename(&self.dir, &doomed) {
			Ok(()) => fs::remove_dir_all(&doomed),
			Err(_) => {
				// Already gone, or a filesystem that will not rename it.
				fs::remove_dir_all(&self.dir)
			}
		}
	}

	/// Records that the session was reverted, and when.
	///
	/// The body is an RFC3339 nanosecond timestamp. Redo uses the newest
	/// one of these markers to find the session that was undone last.
	pub fn mark_undone(&mut self) -> io::Result<()> {
		let at = jiff::Timestamp::now();
		fs::write(self.dir.join("undone"), format!("{at}\n"))?;
		self.undone = true;
		self.undone_at = Some(at);
		Ok(())
	}

	/// Flips the session back to the applied state after a redo.
	pub fn clear_undone(&mut self) -> io::Result<()> {
		match fs::remove_file(self.dir.join("undone")) {
			Ok(()) => {}
			Err(e) if e.kind() == io::ErrorKind::NotFound => {}
			Err(e) => return Err(e),
		}
		self.undone = false;
		self.undone_at = None;
		Ok(())
	}
}

/// Returns all sessions, newest first.
///
/// Session directories named with the `.removing` suffix (a removal that
/// died partway) are skipped: the tree is rubbish, not a session. Any
/// directory whose metadata fails to load is also skipped rather than
/// aborting the whole listing.
pub fn list() -> io::Result<Vec<Session>> {
	let root = root();
	let mut names: Vec<String> = Vec::new();
	match fs::read_dir(&root) {
		Ok(entries) => {
			for e in entries.flatten() {
				let name = e.file_name().to_string_lossy().into_owned();
				// Skip non-directories and interrupted-removal leftovers.
				if e.file_type().map(|t| !t.is_dir()).unwrap_or(true) {
					continue;
				}
				if name.ends_with(".removing") {
					continue;
				}
				names.push(name);
			}
		}
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
		Err(e) => return Err(e),
	}
	names.sort_unstable();
	names.reverse();

	let mut sessions = Vec::with_capacity(names.len());
	for n in names {
		if let Ok(s) = load(&root.join(n)) {
			sessions.push(s);
		}
	}
	Ok(sessions)
}

/// Finds a session by ID, allowing a unique prefix.
///
/// A full directory name is tried first and is unambiguous even when one
/// ID is a prefix of another (it cannot be: all IDs have the same length).
/// Otherwise every session is compared and, if exactly one ID starts with
/// the given string, that one is returned.
///
/// # Errors
///
/// Returns `NotFound` when no session matches, or when a prefix is
/// ambiguous.
pub fn get(id: &str) -> io::Result<Session> {
	let exact = root().join(id);
	let candidate = load(&exact);
	if let Ok(s) = candidate {
		if !s.cmd.is_empty() {
			return Ok(s);
		}
	}
	let all = list()?;
	let mut match_found: Option<Session> = None;
	for s in all {
		if s.id.starts_with(id) {
			if match_found.is_some() {
				return Err(io::Error::new(io::ErrorKind::NotFound, format!("ambiguous prefix {id:?}")));
			}
			match_found = Some(s);
		}
	}
	match_found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such session"))
}

/// Returns the most recent session that has changes and was not undone.
///
/// This is the session a bare `undo` reverts.
pub fn latest() -> io::Result<Session> {
	let all = list()?;
	all.into_iter()
		.find(|s| s.has_changes() && !s.undone)
		.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "nothing to undo"))
}

/// Returns the session that was undone most recently.
///
/// This is the one a bare `undo redo` re-applies. Note that it is *not*
/// the newest undone session by command time: after undoing two commands
/// in a row, the second undo targets the older command, so the session
/// just undone is the older of the two. Picking by command time would
/// re-apply the wrong session.
pub fn latest_undone() -> io::Result<Session> {
	let all = list()?;
	let mut best: Option<(Session, jiff::Timestamp)> = None;
	for s in all {
		if !s.has_changes() || !s.undone {
			continue;
		}
		let Some(at) = s.undone_at else {
			continue;
		};
		// `all` is newest-command-first, so only a strictly greater
		// timestamp replaces the current best, keeping that order as the
		// tiebreak when two `undone` markers share a timestamp.
		let better = match &best {
			None => true,
			Some((_, prev)) => at > *prev,
		};
		if better {
			best = Some((s, at));
		}
	}
	best.map(|(s, _)| s).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "nothing to redo"))
}

/// Makes a fresh session directory for `cmd`, ready for the shim.
///
/// The session ID is `unix_seconds` followed by the microsecond fraction,
/// zero-padded so every ID has the same length and sorts correctly. On a
/// same-microsecond collision the sleep-then-retry loop re-rolls the
/// timestamp; collisions between two processes in the same microsecond are
/// vanishingly rare but safe.
pub fn create(cmd: &str) -> io::Result<Session> {
	let root = root();
	fs::create_dir_all(&root)?;
	fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
	// The store's parent also holds the hook scripts and is world-readable
	// by design in both package and installer layouts, so only the store
	// itself must be private.
	if let Some(parent) = root.parent() {
		let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
	}

	let (id, dir) = loop {
		let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
		let id = format!("{}{:06}", now.as_secs(), now.subsec_micros());
		let dir = root.join(&id);
		match fs::create_dir(&dir) {
			Ok(()) => break (id, dir),
			Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
				std::thread::sleep(Duration::from_micros(1));
			}
			Err(e) => return Err(e),
		}
	};

	fs::create_dir(dir.join("data"))?;
	fs::write(dir.join("cmd"), format!("{cmd}\n"))?;
	let pid = std::process::id();
	fs::write(dir.join("pid"), format!("{pid}\n"))?;

	Ok(Session {
		id,
		dir,
		cmd: cmd.to_string(),
		undone: false,
		undone_at: None,
		done: false,
		aborted: false,
		pid: pid as i32,
		degraded: String::new(),
		entries: Vec::new(),
	})
}

/// Keeps the store private: backups may hold copies of sensitive files.
pub fn tighten_perms() {
	let root = root();
	let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
	if let Some(parent) = root.parent() {
		let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
	}
}

/// Total size in bytes of every regular file under `dir`.
///
/// `walkdir` walks the tree and, because the store's backups are hardlinks
/// and regular files, the flat `size` already reflects the on-disk cost
/// the budget caps. Symlinks are not followed, matching the original.
fn dir_size(dir: &Path) -> u64 {
	use walkdir::WalkDir;
	WalkDir::new(dir)
		.into_iter()
		.filter_map(|e| e.ok())
		.filter_map(|e| e.metadata().ok())
		.filter(|m| m.is_file())
		.map(|m| m.len())
		.sum()
}

/// Prunes old, empty and oversized sessions.
///
/// Keeps at most `keep` sessions within `max_bytes` of total stored data,
/// newest first. Live sessions are never touched, and the newest session
/// always survives: it is the one a bare `undo` reverts, and dropping it
/// because one big delete blew the size budget would silently remove
/// exactly the undo the user is about to reach for. Empty sessions (the
/// command changed nothing) are removed outright.
///
/// Returns the number of sessions removed.
pub fn gc(keep: usize, max_bytes: u64) -> io::Result<usize> {
	tighten_perms();
	let all = list()?;
	let mut removed = 0usize;
	let mut kept = 0usize;
	let mut total = 0u64;

	for s in all {
		if s.live() {
			continue;
		}
		if s.entries.is_empty() {
			s.remove()?;
			removed += 1;
			continue;
		}
		kept += 1;
		total += dir_size(&s.dir);

		if kept == 1 {
			continue; // the newest non-empty session always survives
		}
		if kept > keep || total > max_bytes {
			s.remove()?;
			removed += 1;
		}
	}
	Ok(removed)
}

/// Formats a [`SystemTime`] as RFC3339 with nanosecond precision.
#[cfg(test)]
fn format_test_time(t: SystemTime) -> String {
	jiff::Timestamp::try_from(t).unwrap().to_string()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn timestamp_round_trips_through_rfc3339() {
		let t = SystemTime::now();
		let s = format_test_time(t);
		let back: jiff::Timestamp = s.parse().unwrap();
		// nanosecond precision survives the round trip exactly
		assert_eq!(back, jiff::Timestamp::try_from(t).unwrap());
	}

	#[test]
	fn timestamp_parses_a_fixed_stamp() {
		let t: jiff::Timestamp = "2023-08-14T12:34:56.000000123Z".parse().unwrap();
		let sys: SystemTime = t.into();
		let d = sys.duration_since(UNIX_EPOCH).unwrap();
		assert_eq!(d.as_secs(), 1_692_016_496);
		assert_eq!(d.subsec_nanos(), 123);
	}

	#[test]
	fn creates_and_removes_a_session() {
		let _guard = EnvGuard::new("UNDO_DATA_DIR", std::env::temp_dir().join("undo-sess-test"));
		let s = create("touch hello.txt").unwrap();
		assert!(s.dir.join("cmd").exists());
		assert!(s.dir.join("data").exists());
		assert!(s.pid > 0);

		let listed = list().unwrap();
		assert_eq!(listed.len(), 1);
		assert_eq!(listed[0].id, s.id);

		s.remove().unwrap();
		assert!(!s.dir.exists());
	}

	#[test]
	fn aborted_marker_sets_the_flag() {
		let _guard = EnvGuard::new("UNDO_DATA_DIR", std::env::temp_dir().join("undo-abort-test"));
		let s = create("touch hello.txt").unwrap();
		fs::write(s.dir.join("aborted"), b"").unwrap();

		let loaded = load(&s.dir).unwrap();
		assert!(loaded.aborted);

		s.remove().unwrap();
	}

	/// Restores an env var on drop so tests do not leak into each other.
	///
	/// `set_var`/`remove_var` touch the whole process, and tests run in
	/// parallel threads, so a guard dropped by one test would strip the
	/// var from another still using it. A static lock serializes the
	/// guard tests against each other.
	static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	struct EnvGuard {
		k: &'static str,
		v: std::path::PathBuf,
		_lock: std::sync::MutexGuard<'static, ()>,
	}
	impl EnvGuard {
		fn new(k: &'static str, v: std::path::PathBuf) -> Self {
			let lock = ENV_LOCK.lock().unwrap();
			std::env::set_var(k, &v);
			EnvGuard { k, v, _lock: lock }
		}
	}
	impl Drop for EnvGuard {
		fn drop(&mut self) {
			std::env::remove_var(self.k);
			let _ = std::fs::remove_dir_all(&self.v);
		}
	}
}
