use owo_colors::Style;

use crate::{colors::paint, restore::Direction};

pub fn revert_prompt(dir: &Direction) -> String {
	let promt_raw = match dir {
		Direction::Undo => "\nRevert? [y/N] ",
		Direction::Redo => "\nRe-apply this? [y/N] ",
	};
	paint(promt_raw, Style::new().bold().bright_magenta()).to_string()
}

pub fn interactive_prompt() -> String {
	paint("\nsession [1]: ", Style::new().bold().bright_magenta()).to_string()
}
