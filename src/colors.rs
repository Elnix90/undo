use owo_colors::{OwoColorize, Stream, Style};

/// Applies `style` to `s` unless color is disabled.
pub fn paint(s: &str, style: Style) -> String {
	s.if_supports_color(Stream::Stdout, |text| text.style(style))
		.to_string()
}

/// Dims a path or field unless color is disabled.
pub fn dim(s: &str) -> String {
	s.if_supports_color(Stream::Stdout, |text| text.dimmed())
		.to_string()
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
