//! Command-line interface definitions.
//!
//! This module describes *what* the program accepts, using `clap`'s
//! derive API. The actual behavior of each subcommand lives in
//! [`crate::commands`]; the definitions here map argv to a typed [`Cli`]
//! value.
//!
//! The shape matches the Go original closely:
//!
//! ```text
//! undo              revert the most recent command that changed files
//! undo -i           pick a session, cherry-pick individual entries
//! undo apply <id>   revert a specific session
//! undo redo [id]    re-apply an undone session
//! undo diff [id]    show what a session changed, with content diffs
//! undo run -- cmd   run one command with the shim armed, no hook needed
//! undo list         recent sessions, newest first
//! undo show [id]    what a session changed
//! undo gc           prune old, empty, and oversized sessions
//! undo purge        delete all stored sessions and backups
//! undo doctor       check the install and run a live capture/restore test
//! undo config       show effective settings (or --shell for the hooks)
//! ```
//!
//! The four modifiers (`dry_run`, `yes`, `force`, `purge`) are marked
//! `global`, meaning they can appear anywhere on the command line and
//! apply to every subcommand, exactly as the original allows.

use clap::{Parser, Subcommand};

/// Revert what the last shell command did to the filesystem.
#[derive(Debug, Parser)]
#[command(name = "undo", version, about)]
pub struct Cli {
	/// Pick a session and entries interactively.
	#[arg(short = 'i', long = "interactive", global = true)]
	pub interactive: bool,

	/// Show what would happen without doing it.
	#[arg(short = 'n', long = "dry-run", global = true)]
	pub dry_run: bool,

	/// Skip the confirmation prompt.
	#[arg(short = 'y', long = "yes", global = true)]
	pub yes: bool,

	/// Overwrite files that changed after the session.
	#[arg(long = "force", global = true)]
	pub force: bool,

	/// (purge only) Also delete the stored backups.
	#[arg(long = "purge", global = true)]
	pub purge: bool,

	/// The subcommand to run; omit it to revert the most recent session.
	#[command(subcommand)]
	pub command: Option<Command>,
}

/// The subcommands, one per entry in the usage summary.
#[derive(Debug, Subcommand)]
pub enum Command {
	/// List recent sessions, newest first.
	List,

	/// Show what a session changed.
	Show {
		/// Session id; defaults to the most recent session.
		id: Option<String>,
	},

	/// Revert a specific session.
	Apply {
		/// Session id.
		id: String,
	},

	/// Re-apply an undone session.
	Redo {
		/// Session id; defaults to the last session that was undone.
		id: Option<String>,
	},

	/// Show what a session changed, with content diffs.
	Diff {
		/// Session id; defaults to the most recent session.
		id: Option<String>,
	},

	/// Prune old, empty, and oversized sessions.
	Gc {
		/// Called by the shell hook; prints nothing.
		#[arg(long = "auto", global = true)]
		auto: bool,
	},

	/// Delete all stored sessions and backups.
	Purge,

	/// Run one command with the shim armed, no hook needed.
	Run {
		/// The command and its arguments.
		#[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true, value_name = "CMD")]
		command: Vec<String>,
	},

	/// Check the install and run a live capture/restore self-test.
	Doctor,

	/// Show the effective configuration, or shell-ready assignments.
	Config {
		/// Emit assignments instead of a summary.
		#[arg(long = "shell")]
		shell: bool,

		/// Emit fish `set -gx` assignments (with --shell).
		#[arg(long = "fish")]
		fish: bool,
	},
}

impl Cli {
	/// The command to run plus its arguments, given as raw os args.
	///
	/// `run` must receive the rest of argv verbatim (flags and all), so it
	/// is special-cased before any flag parsing like the Go original does.
	pub fn is_run(raw: &[String]) -> Option<Vec<String>> {
		match raw.first().map(String::as_str) {
			Some("run") => {
				let mut rest = raw[1..].to_vec();
				// `undo run -- cmd...` : drop the explicit separator.
				if rest.first().map(String::as_str) == Some("--") {
					rest.remove(0);
				}
				Some(rest)
			}
			_ => None,
		}
	}
}
