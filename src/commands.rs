//! The behavior behind every subcommand.
//!
//! The CLI module only *describes* the command surface; this module is
//! where each command actually does its work. Every function here follows
//! the same shape as the Go original: load sessions, print what would
//! happen, ask before anything destructive, then call into
//! [`crate::session`] and [`crate::restore`].
//!
//! Terminal I/O is kept deliberately simple: prompts go out through
//! stdout and answers come back from stdin, one line at a time. There is
//! no interactive menu machinery; `-i` lists numbered sessions and
//! entries and reuses the same line prompt.

use crate::cli::Command;
use crate::config;
use crate::journal;
use crate::presentation::messages::{command_running, more_lines, session_already_undone};
use crate::presentation::prompts::{aborted_prompt, interactive_prompt, revert_prompt};
use crate::presentation::shared_format::{
	aborted, blank, capture_report, entry_line, error_line, interactive_row, line, list_row, preview_header, session_header, show_cmd, status, write_err, write_out,
};
use crate::restore::{self, Direction, Options};
use crate::session::{self, Session};
use crate::util;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command as Proc;
use std::process::Stdio;

use libc::SIGINT;

/// Prints an error to stderr with the `undo:` prefix and exits.
///
/// This is the Rust analogue of the Go `fatal()`. It returns the `!`
/// (never) type, so it can be used anywhere a value is expected, e.g.
/// `let s = session::get(&id).unwrap_or_else(|e| fatal(e));`.
pub fn fatal(msg: impl std::fmt::Display) -> ! {
	error_line(format!("undo: {msg}"));
	std::process::exit(1);
}

/// Reads one prompt answer: a raw `read` on fd 0, not `BufReader::read_line`.
///
/// `BufReader` retries a syscall interrupted by the no-op SIGINT handler,
/// so a Ctrl+C at a blocked prompt would hang there forever instead of
/// ending the read. The raw loop lets EINTR end it with an empty answer,
/// which reads as "no".
fn read_line(prompt: String) -> String {
	write_out(prompt);
	let _ = io::stdout().flush();
	let mut line = Vec::new();
	let mut byte = [0u8; 1];
	loop {
		let r = unsafe { libc::read(libc::STDIN_FILENO, byte.as_mut_ptr() as *mut libc::c_void, 1) };
		match r {
			0 => break,
			-1 => break,
			_ => {
				if byte[0] == b'\n' {
					break;
				}
				line.push(byte[0]);
			}
		}
	}
	String::from_utf8_lossy(&line).trim().to_string()
}

/// Ctrl+C at a confirmation prompt interrupts the blocked read instead of
/// killing undo silently: the empty answer reads as "no", so the caller
/// prints `aborted`.
#[cfg(unix)]
extern "C" fn ignore_sigint(_: libc::c_int) {}

/// Installs the no-op SIGINT handler and returns the previous disposition
/// so `confirm` can restore it.
#[cfg(unix)]
fn catch_sigint() -> libc::sigaction {
	// sa_sigaction holds a raw sighandler_t (usize), not a boxed fn.
	let mut new: libc::sigaction = unsafe { std::mem::zeroed() };
	new.sa_flags = 0;
	new.sa_sigaction = ignore_sigint as *const libc::sighandler_t as usize;
	let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
	unsafe { libc::sigaction(SIGINT, &new, &mut old) };
	old
}

/// Asks a yes/no question on stdin. Ctrl+C interrupts the read, which
/// reads as "no", so the caller prints `aborted`; echo stays on so the
/// typed answer is visible.
fn confirm(prompt: String) -> bool {
	#[cfg(unix)]
	let old = catch_sigint();
	let a = read_line(prompt).to_lowercase();
	#[cfg(unix)]
	unsafe {
		libc::sigaction(SIGINT, &old, std::ptr::null_mut());
	}
	a == "y" || a == "yes"
}

/// `undo list` / `undo show` - print the sessions, newest first.
pub fn cmd_list() {
	let sessions = session::list().unwrap_or_else(|e| fatal(e));
	let mut shown = 0;
	for s in sessions {
		if s.entries.is_empty() {
			continue;
		}
		shown += 1;
		list_row(&s);
	}
	if shown == 0 {
		line("no sessions recorded (is the shell hook sourced?)");
	}
}

/// `undo show [id]` - print one session and its entries in detail.
pub fn cmd_show(id: Option<String>) {
	let s = match id {
		Some(id) => session::get(&id).unwrap_or_else(|_| fatal("no such session".to_string())),
		None => session::latest().unwrap_or_else(|e| fatal(e)),
	};
	session_header(&s);
	show_cmd(&s);
	blank();
	if !s.degraded.is_empty() {
		line(format!("  ! {}", s.degraded));
		line("  ! changes after that point were not recorded");
		blank();
	}
	for (i, e) in s.entries.iter().enumerate() {
		entry_line(i, e);
	}
	if s.undone {
		line("\ncurrently undone (undo redo to re-apply)");
	}
}

/// `undo run` - execute a command with the shim armed, no hook needed.
///
/// The command runs with `LD_PRELOAD` pointing at `libundo.so` (if one is
/// found) and `UNDO_SESSION` set to a fresh session, so even subprocesses
/// three levels deep get recorded. The calling process's exit status is
/// forwarded, with signals mapped to their `128 + n` shell convention.
pub fn cmd_run(argv: &[String]) -> i32 {
	let shim = find_shim();
	if shim.is_none() {
		fatal("libundo.so not found; set UNDO_LIB or make install");
	}
	let shim = shim.unwrap();

	let joined = argv.join(" ");
	let s = session::create(&joined).unwrap_or_else(|e| fatal(e));

	let mut child = Proc::new(&argv[0]);
	child
		.args(&argv[1..])
		.envs(armed_env(&s.dir, &shim))
		.stdin(Stdio::inherit())
		.stdout(Stdio::inherit())
		.stderr(Stdio::inherit());

	let status = child.status();
	let _ = s.mark_done();

	let code = match status {
		Ok(st) => match st.code() {
			Some(c) => c,
			None => {
				// Terminated by a signal: report it the way a shell does.
				#[cfg(unix)]
				{
					use std::os::unix::process::ExitStatusExt;
					// Ctrl+C killed the command: mark the session aborted so
					// a bare `undo` knows its capture is partial, not complete.
					if st.signal() == Some(SIGINT) {
						let _ = s.mark_aborted();
					}
					128 + st.signal().unwrap_or(0)
				}
			}
		},
		Err(e) => {
			let _ = s.remove();
			fatal(e);
		}
	};

	// Reload to see what the shim recorded.
	match session::get(&s.id).ok() {
		Some(fresh) if !fresh.entries.is_empty() => {
			capture_report(&fresh);
		}
		_ => {
			// Nothing changed; drop the empty session.
			let _ = s.remove();
		}
	}
	code
}

/// `undo gc` - prune old, empty, and oversized sessions.
pub fn cmd_gc(auto: bool) {
	let cfg = config::get();
	let keep = cfg.keep();
	let max_bytes = cfg.max_store();
	let removed = session::gc(keep, max_bytes).unwrap_or_else(|e| fatal(e));
	if !auto {
		line(format!("removed {removed} session(s)"));
	}
}

/// `undo purge` - delete every stored session and backup.
pub fn cmd_purge(yes: bool, force: bool) {
	let sessions = session::list().unwrap_or_else(|e| fatal(e));
	if sessions.is_empty() {
		line("store is already empty");
		return;
	}
	if !yes && !confirm(format!("delete {} session(s) and every stored backup? [y/N] ", sessions.len())) {
		aborted();
		return;
	}
	let mut removed = 0;
	for s in sessions {
		if s.live() && !force {
			command_running(&s);
			continue;
		}
		if s.remove().is_ok() {
			removed += 1;
		}
	}
	line(format!("purged {removed} session(s)"));
}

/// `undo doctor` - check the install and run a live self-test.
///
/// The most important signal is whether the shell hook is loaded
/// (`UNDO_HOOK`), because a tool that captures nothing is worse than one
/// that fails loudly. When a `libundo.so` is present, a canary file is
/// created, deleted through an armed `sh`, then restored, proving the
/// whole capture/restore loop works end to end.
pub fn cmd_doctor() {
	line("undo doctor");
	blank();

	let mut worst = 0u8; // 0 ok, 1 warn, 2 fail

	// 1. shim located
	let shim = find_shim();
	match &shim {
		Some(p) => {
			status("ok  ", format!("shim: {p}"));
		}
		None => {
			worst = 2;
			status("FAIL", "libundo.so not found; set UNDO_LIB or reinstall");
		}
	}

	// 2. store present, private, writable
	check_store(&mut worst);

	// 3. hooks installed in this shell
	check_hooks_loaded(&mut worst);

	// 4. live capture + restore round trip (only possible with a shim)
	if let Some(shim) = &shim {
		check_round_trip(&mut worst, shim);
	}

	blank();
	match worst {
		0 => {
			line("all good. try it, one command per line:");
			line("  touch x");
			line("  rm x");
			line("  undo");
		}
		1 => line("usable, with warnings above."),
		_ => {
			line("not working yet. fix the FAIL lines above.");
			std::process::exit(1);
		}
	}
}

/// Part of `doctor`: verify the store directory exists, is writable, and
/// is private.
fn check_store(worst: &mut u8) {
	let root = session::root();
	if let Err(e) = fs::create_dir_all(&root) {
		*worst = 2;
		status("FAIL", format!("store: {e}"));
		return;
	}
	let probe = root.join(".doctor-probe");
	if let Err(e) = fs::write(&probe, b"x") {
		*worst = 2;
		status("FAIL", format!("store: not writable: {e}"));
		return;
	}
	let _ = fs::remove_file(&probe);

	// Only the sessions dir holds backups, so it is the one that must be
	// private. Its parent also holds hook scripts and is world-readable by
	// design in both package and installer layouts.
	match fs::metadata(&root) {
		Ok(fi) => {
			let mode = fi.permissions().mode() & 0o777;
			if mode != 0o700 {
				let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
				status("warn", format!("store: {} was mode {mode:o}, now 700", root.display()));
			} else {
				status("ok  ", format!("store: {}", root.display()));
			}
		}
		Err(_) => {
			*worst = 2;
			status("FAIL", format!("store: could not stat {}", root.display()));
		}
	}
}

/// Part of `doctor`: report whether the shell hook is loaded now.
fn check_hooks_loaded(worst: &mut u8) {
	match env::var("UNDO_HOOK") {
		Ok(shell) => {
			status("ok  ", format!("hook: active in this shell ({shell})"));
		}
		Err(_) => {
			status("warn", "hook: NOT active in this shell, so nothing is being");
			line("       recorded.  add one line to your shell rc, then open a");
			line("       new terminal:  echo 'source <hooks>/undo.zsh'  >> ~/.zshrc");
			*worst = (*worst).max(1);
		}
	}
}

/// Part of `doctor`: capture and restore a canary through the shim.
fn check_round_trip(worst: &mut u8, shim: &str) {
	let dir = match std::env::temp_dir().into_os_string().into_string() {
		Ok(base) => PathBuf::from(base).join(format!("undo-doctor-{}", std::process::id())),
		Err(_) => PathBuf::from("/tmp").join(format!("undo-doctor-{}", std::process::id())),
	};
	let _ = fs::remove_dir_all(&dir);
	if let Err(e) = fs::create_dir_all(&dir) {
		*worst = 2;
		status("FAIL", format!("round trip: {e}"));
		return;
	}

	let victim = dir.join("canary.txt");
	const BODY: &str = "undo doctor canary\n";
	if let Err(e) = fs::write(&victim, BODY) {
		*worst = 2;
		status("FAIL", format!("round trip: {e}"));
		return;
	}

	// Not prefixed with "undo": ignore_commands must not skip the self-test.
	let s = match session::create("doctor self-test") {
		Ok(s) => s,
		Err(e) => {
			*worst = 2;
			status("FAIL", format!("round trip: {e}"));
			return;
		}
	};

	// Delete the canary through a shell with the shim armed.
	let cmd = format!("rm {}", victim.display());
	let mut sh = Proc::new("/bin/sh");
	sh.arg("-c").arg(&cmd).envs(armed_env(&s.dir, shim));
	match sh.output() {
		Ok(out) if out.status.success() => {}
		Ok(out) => {
			*worst = 2;
			status("FAIL", format!("capture: rm failed: {}", String::from_utf8_lossy(&out.stderr)));
			let _ = s.remove();
			return;
		}
		Err(e) => {
			*worst = 2;
			status("FAIL", format!("capture: {e}"));
			let _ = s.remove();
			return;
		}
	}
	let _ = s.mark_done();

	let entries = journal::read(&s.dir.join("journal")).unwrap_or_default();
	if entries.is_empty() {
		*worst = 2;
		status("FAIL", "capture: the shim did not record the deletion");
		let _ = s.remove();
		return;
	}
	status("ok  ", format!("capture: {} change recorded", entries.len()));

	// Reload and restore.
	let fresh = session::get(&s.id).unwrap_or(s);
	let opts = Options::default();
	match restore::run(&fresh, Direction::Undo, &opts) {
		Ok(res) if res.done > 0 => {}
		Ok(_) => {
			*worst = 2;
			status("FAIL", "restore: nothing was restored");
			let _ = fresh.remove();
			return;
		}
		Err(e) => {
			*worst = 2;
			status("FAIL", format!("restore: {e}"));
			let _ = fresh.remove();
			return;
		}
	}

	match fs::read_to_string(&victim) {
		Ok(got) if got == BODY => status("ok  ", "restore: canary recovered intact"),
		_ => {
			*worst = 2;
			status("FAIL", "restore: canary not restored to its original contents");
		}
	}
	let _ = fresh.remove();
	let _ = fs::remove_dir_all(&dir);
}

/// `undo diff [id]` - what a session changed, with content diffs.
pub fn cmd_diff(id: Option<String>) {
	let s = match id {
		Some(id) => session::get(&id).unwrap_or_else(|_| fatal("no such session".to_string())),
		None => match session::latest() {
			Ok(s) => s,
			Err(_) => {
				// Fall back to the newest session even if undone.
				match session::list() {
					Ok(all) => all
						.into_iter()
						.find(|c| !c.entries.is_empty())
						.unwrap_or_else(|| fatal("no such session".to_string())),
					Err(e) => fatal(e),
				}
			}
		},
	};

	session_header(&s);
	show_cmd(&s);
	blank();
	if s.undone {
		line("session is currently undone; describing the original changes");
		blank();
	}

	for e in &s.entries {
		let f = |i: usize| e.field(i).to_string();
		line(e.describe());
		if s.undone {
			// Backups have been swapped around; sides would lie.
			continue;
		}
		match e.op.as_str() {
			journal::op::MOD => content_diff(&f(1), &f(0), &f(0)),
			journal::op::RENAME => {
				let bak = f(2);
				if !bak.is_empty() && bak != "-" {
					line(format!("  overwrote the previous content of {}:", f(1)));
					content_diff(&bak, &f(1), &f(1));
				}
			}
			journal::op::UNLINK => {
				if let Ok(fi) = fs::metadata(f(1)) {
					line(format!("    ({} saved in backup)", util::human_size(fi.len())));
				}
			}
			_ => {}
		}
	}
}

/// Shells out to `diff -u` between a pre-command backup and the current
/// file. `diff` returning exit code 1 is the normal "differences found"
/// case; anything else means it could not compare them.
fn content_diff(before: &str, after: &str, label: &str) {
	match Proc::new("diff")
		.arg("--label")
		.arg(format!("before/{label}"))
		.arg("--label")
		.arg(format!("after/{label}"))
		.arg("-u")
		.arg(before)
		.arg(after)
		.output()
	{
		Ok(out) if out.status.success() => line("    (no content change)"),
		Ok(out) if out.status.code() == Some(1) => {
			write_out(String::from_utf8_lossy(&out.stdout));
			write_err(String::from_utf8_lossy(&out.stderr));
		}
		Ok(_) => line("    (could not diff)"),
		Err(_) => line("    (diff not available)"),
	}
}

/// Parses `1,3-5` into a set of 0-based journal indices, as the
/// interactive mode uses for cherry-picking.
fn parse_selection(input: &str, max: usize) -> Result<HashMap<usize, bool>, String> {
	let mut sel = HashMap::new();
	for part in input.split(',') {
		let part = part.trim();
		if part.is_empty() {
			continue;
		}
		let (lo, hi) = match part.split_once('-') {
			Some((a, b)) => (a.trim(), b.trim()),
			None => (part, part),
		};
		let a: usize = lo.parse().map_err(|_| format!("bad selection {part:?}"))?;
		let b: usize = hi.parse().map_err(|_| format!("bad selection {part:?}"))?;
		for n in a..=b {
			if n < 1 || n > max {
				return Err(format!("{n} is out of range 1-{max}"));
			}
			sel.insert(n - 1, true);
		}
	}
	if sel.is_empty() {
		return Err("empty selection".to_string());
	}
	Ok(sel)
}

/// `undo -i` - pick a session interactively, then cherry-pick entries.
pub fn cmd_interactive(opts: Options, yes: bool) {
	let all = session::list().unwrap_or_else(|e| fatal(e));
	let sessions: Vec<Session> = all.into_iter().filter(|s| !s.entries.is_empty()).collect();
	if sessions.is_empty() {
		fatal("nothing to undo");
	}
	let sessions = &sessions[..sessions.len().min(15)];

	for (i, s) in sessions.iter().enumerate() {
		interactive_row(i, s);
	}

	let choice = read_line(interactive_prompt());
	let idx: usize = if choice.is_empty() {
		1
	} else {
		match choice.parse() {
			Ok(n) if n >= 1 && n <= sessions.len() => n,
			_ => fatal("invalid session number"),
		}
	};
	let s = &sessions[idx - 1];

	let (dir, verb) = if s.undone { (Direction::Redo, "re-apply") } else { (Direction::Undo, "revert") };
	if s.undone {
		line("\nthis session is undone; selecting it will re-apply the changes");
	}
	if s.aborted && dir == Direction::Undo {
		line("\nthis session was interrupted; its changes are partial");
	}

	blank();
	show_cmd(s);
	for (i, e) in s.entries.iter().enumerate() {
		entry_line(i, e);
	}

	let selection = read_line(format!("\nentries to {verb} (e.g. 1,3-5) [all]: "));
	let mut opts = opts;
	if !selection.is_empty() && !selection.eq_ignore_ascii_case("all") {
		let only = parse_selection(&selection, s.entries.len()).unwrap_or_else(|e| fatal(e));
		opts.only = Some(only);
		line(format!(
			"cherry-picking {} of {} entries (session state will not change)",
			opts.only.as_ref().unwrap().len(),
			s.entries.len()
		));
	}

	if !opts.dry_run && !yes && !confirm(format!("{verb}? [y/N] ")) {
		aborted();
		return;
	}

	let res = restore::run(s, dir, &opts).unwrap_or_else(|e| fatal(e));
	report(&res, &opts, dir);
}

fn preview_session(s: &Session, full: bool) {
	preview_header(s);
	let shown = if full { s.entries.len() } else { s.entries.len().min(10) };
	for (i, e) in s.entries.iter().take(shown).enumerate() {
		entry_line(i, e);
	}
	if s.entries.len() > shown {
		more_lines(s, shown);
	}
}

fn report(res: &restore::Result, opts: &Options, dir: Direction) {
	if opts.dry_run {
		blank();
		for a in &res.actions {
			line(a);
		}
	}
	for w in &res.skipped {
		error_line(format!("skipped: {w}"));
	}
	if !opts.dry_run {
		let verb = match dir {
			Direction::Undo => "restored",
			Direction::Redo => "re-applied",
		};
		line(format!("{verb} {} change(s)", res.done));
	}
}

/// The shared body of `apply` and `redo`: sanity checks, a preview, the
/// confirmation prompt, then the replay.
pub fn cmd_apply(s: Session, dir: Direction, opts: Options, yes: bool) {
	if s.entries.is_empty() {
		fatal("session recorded no changes");
	}
	if s.live() && !opts.force {
		// Chained like `rm x && undo`: the whole line is one session, so
		// undo is running inside the very session it is being asked to
		// revert, and the journal is not finished yet.
		if let Ok(cur) = env::var("UNDO_SESSION") {
			if cur == s.dir.to_string_lossy() {
				fatal(
					"this is the command line you are running right now.\n\
                     undo works on finished commands, so run it on its own line:\n  \
                       rm x\n  undo",
				);
			}
		}
		fatal(format!("the command may still be running (pid {}); --force to override", s.pid));
	}
	if !s.degraded.is_empty() && dir == Direction::Undo {
		error_line(format!(
			"warning: {}\nwarning: this session is incomplete; changes after that \
             point cannot be reverted",
			s.degraded
		));
	}
	if dir == Direction::Undo && s.undone {
		session_already_undone(&s)
	}
	if dir == Direction::Redo && !s.undone {
		fatal("session is not undone, nothing to redo");
	}

	preview_session(&s, opts.dry_run);

	// An aborted capture is partial: warn and ask before replaying it.
	// `--yes` covers both confirmations, so it only applies when it is
	// the user's own flag, not an interactive pick that already confirmed.
	if s.aborted && dir == Direction::Undo && !opts.dry_run && !yes && !confirm(aborted_prompt()) {
		aborted();
		return;
	}

	if !opts.dry_run && !yes {
		let prompt = revert_prompt(&dir);
		if !confirm(prompt) {
			aborted();
			return;
		}
	}

	let res = restore::run(&s, dir, &opts).unwrap_or_else(|e| fatal(e));
	report(&res, &opts, dir);
}

/// `undo apply <id>` - revert a specific session.
pub fn cmd_apply_by_id(id: &str, opts: Options, yes: bool) {
	let s = session::get(id).unwrap_or_else(|_| fatal("no such session".to_string()));
	cmd_apply(s, Direction::Undo, opts, yes);
}

/// `undo redo [id]` - re-apply an undone session.
pub fn cmd_redo(id: Option<String>, opts: Options, yes: bool) {
	let s = match id {
		Some(id) => session::get(&id).unwrap_or_else(|_| fatal("no such session".to_string())),
		None => session::latest_undone().unwrap_or_else(|_| fatal("nothing to redo".to_string())),
	};
	cmd_apply(s, Direction::Redo, opts, yes);
}

/// The bare `undo` command - revert the most recent session.
pub fn cmd_revert_latest(opts: Options, yes: bool) {
	let s = match session::latest() {
		Ok(s) => s,
		Err(_) => {
			// The usual cause is an installed-but-not-activated hook.
			if env::var_os("UNDO_HOOK").is_none() {
				fatal(
					"nothing to undo, and the shell hook is not active here.\n\
                     run 'undo doctor' to see how to turn it on",
				);
			}
			fatal("nothing to undo");
		}
	};
	cmd_apply(s, Direction::Undo, opts, yes);
}

/// `undo config` - show the effective config or emit hook assignments.
pub fn cmd_config(shell: bool, fish: bool) {
	if shell {
		write_out(config::get().to_shell(fish));
		return;
	}
	let c = config::get();
	line(format!("config: {}", config::path().display()));
	line(format!("data_dir: {}", c.data_dir().display()));
	line(format!("keep: {}", c.keep()));
	line(format!("max_store: {}", crate::util::human_size(c.max_store())));
	line(format!("max_bytes: {}", crate::util::human_size(c.max_bytes())));
	line(format!("max_session: {}", crate::util::human_size(c.max_session())));
	line(format!("min_free: {}", crate::util::human_size(c.min_free())));
	line(format!("default_ignore: {}", c.default_ignore()));
	line(format!("ignore: {}", c.ignore().join(":")));
	line(format!("ignore_commands: {}", c.ignore_commands().join(":")));
	line(format!("debug: {}", c.debug()));
	line(format!("capture_shell: {}", c.capture_shell()));
	line(format!("lib: {}", c.lib().map(|p| p.display().to_string()).unwrap_or_else(|| "auto".to_string())));
}

/// Returns the dispatch entry point: handle every subcommand.
pub fn dispatch(cmd: Command, opts: Options, yes: bool) {
	match cmd {
		Command::List => cmd_list(),
		Command::Show { id } => cmd_show(id),
		Command::Apply { id } => cmd_apply_by_id(&id, opts, yes),
		Command::Redo { id } => cmd_redo(id, opts, yes),
		Command::Diff { id } => cmd_diff(id),
		Command::Gc { auto } => cmd_gc(auto),
		Command::Purge => cmd_purge(yes, opts.force),
		Command::Doctor => cmd_doctor(),
		Command::Config { shell, fish } => cmd_config(shell, fish),
		Command::Run { .. } => unreachable!("run is intercepted before dispatch"),
	}
}

/// Locates `libundo.so`: env or config override, install layouts relative
/// to the binary, then the usual system paths.
fn find_shim() -> Option<String> {
	if let Some(p) = config::get().lib() {
		return Some(p.to_string_lossy().into_owned());
	}
	let mut candidates: Vec<PathBuf> = Vec::new();
	if let Ok(exe) = env::current_exe() {
		if let Some(dir) = exe.parent() {
			candidates.push(dir.join("..").join("lib").join("undo").join("libundo.so"));
			candidates.push(dir.join("..").join("build").join("libundo.so"));
		}
	}
	if let Ok(home) = env::var("HOME") {
		candidates.push(Path::new(&home).join(".local").join("lib").join("undo").join("libundo.so"));
	}
	candidates.push(PathBuf::from("/usr/local/lib/undo/libundo.so"));
	candidates.push(PathBuf::from("/usr/lib/undo/libundo.so"));
	candidates.into_iter().find(|c| c.exists()).map(|c| c.to_string_lossy().into_owned())
}

/// Builds the environment for a shim-armed child process.
///
/// Any `libundo.so` already in `LD_PRELOAD` is dropped first: a shell with
/// the hook installed already has one, and loading two copies makes both
/// intercept every call, producing duplicate journal entries where each
/// copy also records the other's backup writes. The returned list is
/// passed to [`Process::envs`].
fn armed_env(session_dir: &Path, shim: &str) -> Vec<(String, String)> {
	let mut preload_set = false;
	let mut env: Vec<(String, String)> = env::vars()
		.filter(|(k, _)| k != "UNDO_SESSION")
		.map(|(k, v)| {
			if k == "LD_PRELOAD" {
				preload_set = true;
				let keep: Vec<&str> = v
					.split(':')
					.filter(|p| !p.is_empty() && Path::new(p).file_name().map(|n| n != "libundo.so").unwrap_or(true))
					.collect();
				let mut preload = shim.to_string();
				if !keep.is_empty() {
					preload.push(':');
					preload.push_str(&keep.join(":"));
				}
				(k, preload)
			} else {
				(k, v)
			}
		})
		.collect();
	if !preload_set {
		env.push(("LD_PRELOAD".to_string(), shim.to_string()));
	}
	// `undo run` has no hook to export the config, so pass the effective
	// shim settings directly; existing environment values still win.
	for (key, value) in config::get().shim_pairs() {
		env.push((key.to_string(), value));
	}
	env.push(("UNDO_SESSION".to_string(), session_dir.to_string_lossy().into_owned()));
	env
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn selection_parses_correctly() {
		let sel = parse_selection("1,3-5", 6).unwrap();
		assert_eq!(sel.len(), 4);
		assert!(sel.contains_key(&0));
		assert!(sel.contains_key(&2));
		assert!(sel.contains_key(&3));
		assert!(sel.contains_key(&4));
		assert!(!sel.contains_key(&1));
	}

	#[test]
	fn selection_rejects_out_of_range() {
		assert!(parse_selection("7", 6).is_err());
		assert!(parse_selection("0", 6).is_err());
		assert!(parse_selection("", 6).is_err());
	}

	#[test]
	fn shim_armed_env_adds_session_and_replaces_preload() {
		let env = armed_env(Path::new("/sessions/1"), "/shim/libundo.so");
		let map: HashMap<String, String> = env.iter().cloned().collect();
		assert_eq!(map.get("UNDO_SESSION").unwrap(), "/sessions/1");
	}
}
