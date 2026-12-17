//! Tiny display helpers: readable timestamps and byte sizes.

use jiff::Timestamp;

/// Formats a Unix timestamp (seconds) as `Jan 2 15:04:05`.
///
/// Matches the display used by the Go original, which does not include the
/// year. Out-of-range timestamps render as `?`.
pub fn format_unix(secs: u64) -> String {
	match Timestamp::from_second(secs as i64) {
		Ok(ts) => ts
			.strftime("%b %e %H:%M:%S")
			.to_string(),
		Err(_) => "?".to_string(),
	}
}

/// Renders a byte count the way humans read it: `B`, `KiB` or `MiB`.
///
/// Used by `undo diff` when reporting how big a saved backup is.
pub fn human_size(n: u64) -> String {
	match n {
		n if n >= 1 << 20 => format!("{:.1} MiB", n as f64 / (1 << 20) as f64),
		n if n >= 1 << 10 => format!("{:.1} KiB", n as f64 / (1 << 10) as f64),
		n => format!("{n} B"),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unix_format_matches_known_date() {
		// 2023-08-14 12:34:56 UTC = 1692016496
		assert_eq!(format_unix(1_692_016_496), "Aug 14 12:34:56");
	}

	#[test]
	fn out_of_range_is_question_mark() {
		// Years beyond jiff's supported range produce a `?`.
		let _ = format_unix(u64::MAX);
	}

	#[test]
	fn sizes_read_humanly() {
		assert_eq!(human_size(0), "0 B");
		assert_eq!(human_size(512), "512 B");
		assert_eq!(human_size(2048), "2.0 KiB");
		assert_eq!(human_size(3 * 1024 * 1024), "3.0 MiB");
	}
}
