use owo_colors::Style;

use crate::{
	colors::paint,
	commands::fatal,
	presentation::shared_format::{error_line, line, short_id},
	session::Session,
};

pub fn command_running(s: &Session) {
	error_line(format!("skipped {}: command may still be running (pid {})", short_id(&s.id), s.pid));
}

pub fn more_lines(s: &Session, shown: usize) {
	let display_remaining_msg = format!("undo show {}", &s.id);
	let remaining = (s.entries.len() - shown).to_string();
	line(format!(
		"   … and {} more ({})",
		paint(&remaining, Style::new().green()),
		paint(&display_remaining_msg, Style::new().bold().purple())
	));
}

pub fn session_already_undone(s: &Session) {
	fatal(format!("session was already undone (undo redo {} to re-apply)", short_id(&s.id)));
}
