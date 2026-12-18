use std::fmt::Display;

use owo_colors::Style;

use crate::{
	colors::{dim, paint},
	journal,
	session::Session,
	util,
};

// Every terminal write goes through these helpers: no command body
// reaches for a print macro itself.
pub fn line(text: impl Display) {
	println!("{text}");
}

pub fn blank() {
	println!();
}

pub fn error_line(text: impl Display) {
	eprintln!("{text}");
}

pub fn write_out(text: impl Display) {
	print!("{text}");
}

pub fn write_err(text: impl Display) {
	eprint!("{text}");
}

/// Truncates a session id for display: `undo` works fine on unique
/// prefixes, and everything printed stays short enough for a line.
pub fn short_id(id: &str) -> String {
	let mut id = id.trim();
	if id.len() > 14 {
		id = &id[..14];
	}
	paint(id, Style::new().cyan())
}

/// Reads the first 18 digits of a session id as a Unix timestamp and
/// renders them as a clock time; `?` when the id is not a number.
pub fn when(id: &str) -> String {
	let sec_part = &id[..id
		.len()
		.min(10)];
	let formatted = match sec_part.parse::<u64>() {
		Ok(secs) => util::format_unix(secs),
		Err(_) => "?".to_string(),
	};
	dim(&formatted)
}

pub fn changes(s: &Session) -> String {
	let formatted = format!(
		"{:4} changes",
		s.entries
			.len()
	);
	paint(&formatted, Style::new().green())
}

fn truncate(s: &str, max: usize) -> String {
	if s.len() <= max {
		return s.to_string();
	}
	let mut s = s[..max - 3].to_string();
	s.push_str("...");
	s
}

/// `undo list` bodies share this formatter: one line per session.
pub fn show_entry_line(i: usize, e: &journal::Entry) -> String {
	format!("  {:2}  {}", i + 1, e.describe())
}

/// Header shared by `undo show` and `undo diff`.
pub fn session_header(s: &Session) {
	line(format!("session {} ({})", short_id(&s.id), when(&s.id)));
}

/// `$ command` line shared by `undo show` and the interactive picker.
pub fn cmd(s: &Session) {
	line(format!("$ {}", s.cmd));
}

/// `$ command  (when, changes)` line used by previews.
pub fn preview_header(s: &Session) {
	line(format!("$ {}  ({}, {})", s.cmd, when(&s.id), changes(s)));
}

/// One `undo list` row: mark, short id, time, count, truncated command.
pub fn list_row(s: &Session) {
	let mark = if s.undone {
		"u"
	} else if !s
		.degraded
		.is_empty()
	{
		"!"
	} else {
		" "
	};
	let command = truncate(&s.cmd, 60);
	line(format!("{} {}  {}  {}  {command}", paint(mark, Style::new().yellow()), short_id(&s.id), when(&s.id), changes(s)));
}

/// One `undo -i` row: index, mark, time, count, truncated dimmed command.
pub fn interactive_row(i: usize, s: &Session) {
	let mark = if s.undone { "u" } else { " " };
	let command = dim(&truncate(&s.cmd, 55));
	line(format!("{:2} {mark} {}  {}  {command}", i + 1, when(&s.id), changes(s)));
}

fn status_line(kind: &str, text: impl Display) -> String {
	format!("[{kind}] {text}")
}

/// `undo doctor` check result: `[ok  ]`, `[warn]` or `[FAIL]`.
pub fn status(kind: &str, text: impl Display) {
	line(status_line(kind, text));
}

pub fn aborted() {
	line("aborted");
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn status_line_uses_fixed_width_kind() {
		assert_eq!(status_line("ok  ", "shim"), "[ok  ] shim");
		assert_eq!(status_line("FAIL", "store"), "[FAIL] store");
	}

	#[test]
	fn long_commands_are_ellipsized() {
		assert_eq!(truncate("short", 10), "short");
		assert_eq!(truncate("1234567890123", 10), "1234567...");
	}

	#[test]
	fn when_handles_bad_ids() {
		assert_eq!(when("not a number"), "?");
	}

	#[test]
	fn short_id_truncates_long_ids() {
		assert_eq!(short_id("12345678901234"), "12345678901234");
		assert_eq!(short_id("12345678901234567890"), "12345678901234");
	}
}
