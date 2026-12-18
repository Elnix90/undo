use owo_colors::OwoColorize;
use std::io::IsTerminal;

/// True when colored output makes sense right now: stdout is a terminal,
/// the user has not set `NO_COLOR`, and `TERM` is not `dumb`.
fn color_enabled() -> bool {
	std::io::stdout().is_terminal()
		&& !std::env::var_os("NO_COLOR").is_some()
		&& std::env::var("TERM")
			.map(|t| t != "dumb")
			.unwrap_or(true)
}

/// Applies `style` to `s` unless color is disabled.
pub fn paint(s: &str, style: owo_colors::Style) -> String {
	if !color_enabled() {
		s.to_string()
	} else {
		style
			.style(s)
			.to_string()
	}
}

/// Dims a path or field unless color is disabled.
pub fn dim(s: &str) -> String {
	if !color_enabled() {
		s.to_string()
	} else {
		s.dimmed()
			.to_string()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn color_helpers_pass_text_through() {
		// stdout is not a TTY under `cargo test`, so every helper must be a
		// no-op and return the input unchanged.
		assert_eq!(paint("deleted   ", owo_colors::Style::new().red()), "deleted   ");
		assert_eq!(dim("/tmp/x"), "/tmp/x");
	}
}
