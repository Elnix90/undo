use owo_colors::Style;

use crate::{colors::paint, restore::Direction};

pub fn revert_prompt(dir: &Direction) -> String {
	let promt_raw = match dir {
		Direction::Undo => "\nRevert? [y/N] ",
		Direction::Redo => "\nRe-apply this? [y/N] ",
	};
	paint(promt_raw, Style::new().bold().bright_magenta()).to_string()
}

/// The confirmation shown when reverting a session SIGINT interrupted.
/// An aborted capture holds pre-images only; replaying them is a guess,
/// so the user is asked before it happens.
pub fn aborted_prompt() -> String {
	paint("\nthis session was interrupted; its changes are partial. revert anyway? [y/N] ", Style::new().bold().bright_magenta()).to_string()
}

pub fn interactive_prompt() -> String {
	paint("\nsession [1]: ", Style::new().bold().bright_magenta()).to_string()
}
