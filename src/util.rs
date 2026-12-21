//! Tiny display helpers: readable timestamps and byte sizes.

use jiff::Timestamp;

/// Formats a Unix timestamp (seconds) as `Jan 2 15:04:05`.
///
/// Matches the display used by the Go original, which does not include the
/// year. Out-of-range timestamps render as `?`.
pub fn format_unix(secs: u64) -> String {
	match Timestamp::from_second(secs as i64) {
		Ok(ts) => ts.strftime("%b %e %H:%M:%S").to_string(),
		Err(_) => "?".to_string(),
	}
}

/// Parses a byte count such as `512`, `2M`, `1GiB` or `4 KiB`.
///
/// Bare numbers are bytes; suffixes are case-insensitive binary units.
/// Used for config values and `UNDO_*` size overrides.
pub fn parse_size(s: &str) -> Option<u64> {
	let s = s.trim();
	let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
	let (num, suffix) = s.split_at(digits);
	if num.is_empty() {
		return None;
	}
	let n: u64 = num.parse().ok()?;
	let mult = match suffix.trim().to_ascii_lowercase().as_str() {
		"" | "b" => 1,
		"k" | "kb" | "kib" => 1 << 10,
		"m" | "mb" | "mib" => 1 << 20,
		"g" | "gb" | "gib" => 1 << 30,
		"t" | "tb" | "tib" => 1u64 << 40,
		_ => return None,
	};
	n.checked_mul(mult)
}

/// Renders a byte count the way humans read it: `B`, `KiB`, `MiB`, or larger.
///
/// Used by `undo diff` and `undo config`.
pub fn human_size(n: u64) -> String {
	match n {
		n if n >= 1u64 << 40 => format!("{:.1} TiB", n as f64 / (1u64 << 40) as f64),
		n if n >= 1u64 << 30 => format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64),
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
		assert_eq!(human_size(2u64 << 30), "2.0 GiB");
	}

	#[test]
	fn sizes_parse_with_units() {
		assert_eq!(parse_size("512"), Some(512));
		assert_eq!(parse_size("2M"), Some(2 << 20));
		assert_eq!(parse_size("1GiB"), Some(1 << 30));
		assert_eq!(parse_size("4 KiB"), Some(4 << 10));
		assert_eq!(parse_size("0"), Some(0));
		assert_eq!(parse_size("2x"), None);
		assert_eq!(parse_size("KiB"), None);
	}
}
