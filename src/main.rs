//! `undo` - revert what the last shell command did to the filesystem.
//!
//! This is a from-scratch Rust port of the Go tool at
//! <https://github.com/edaywalid/undo>.
//!
//! A shell hook (zsh, bash, fish, see `shell/` in the original) arms a
//! small `LD_PRELOAD` library around every command. While armed, the
//! library intercepts destructive libc calls and, before each one goes
//! through, saves the affected file into a per-command session and
//! appends one line to a journal. Deletions are saved by hardlink, so
//! removing gigabytes copies no data. This binary is the *reader* side
//! of that contract: it locates sessions, parses their journals, and
//! replays them to put the filesystem back.
//!
//! Each command that changed something gets one session directory under
//! `~/.local/share/undo/sessions/`. The journal is bidirectional -
//! `undo` walks it newest-first, `redo` walks it oldest-first - and both
//! directions park data in the store rather than destroying it, so a
//! session can be undone and re-applied as many times as you like.

mod cli;
mod commands;
mod journal;
mod restore;
mod session;
mod util;

use clap::Parser;
use restore::Options;

fn main() {
	// `undo run` takes the rest of argv verbatim, before any flag parsing,
	// because flags are part of the command being run, not options to undo.
	let raw: Vec<String> = std::env::args()
		.skip(1)
		.collect();
	if let Some(argv) = cli::Cli::is_run(&raw) {
		let code = commands::cmd_run(&argv);
		std::process::exit(code);
	}

	let cli = cli::Cli::parse();

	if cli.interactive {
		commands::cmd_interactive(default_options(&cli), cli.yes);
		return;
	}

	let opts = default_options(&cli);

	match cli.command {
		None => commands::cmd_revert_latest(opts, cli.yes),
		Some(cmd) => commands::dispatch(cmd, opts, cli.yes),
	}
}

/// Builds the replay options every command shares from the parsed CLI.
///
/// The store budget lives at `UNDO_MAX_STORE` with a 1 GiB default; it is
/// read here once so `gc` and friends share one definition.
fn default_options(cli: &cli::Cli) -> Options {
	Options {
		dry_run: cli.dry_run,
		force: cli.force,
		only: None,
	}
}
