//! User configuration from `undo.toml`.
//!
//! The file lives at `UNDO_CONFIG`, or `$XDG_CONFIG_HOME/undo/undo.toml`,
//! or `~/.config/undo/undo.toml`. The CLI parses it once and exports the
//! effective values to the shim; environment variables still win.

use crate::util::parse_size;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Path to the config file, honoring the environment override.
pub fn path() -> PathBuf {
	if let Some(p) = env::var_os("UNDO_CONFIG") {
		if !p.is_empty() {
			return PathBuf::from(p);
		}
	}
	let base = env::var_os("XDG_CONFIG_HOME")
		.filter(|v| !v.is_empty())
		.map(PathBuf::from)
		.or_else(|| env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| Path::new(&h).join(".config")))
		.unwrap_or_else(|| PathBuf::from(".config"));
	base.join("undo").join("undo.toml")
}

/// The parsed file, loaded once. Values still consult the environment on
/// every read, so setting a variable after load takes effect immediately.
pub fn get() -> &'static Config {
	static CONFIG: OnceLock<Config> = OnceLock::new();
	CONFIG.get_or_init(Config::load)
}

#[derive(Debug, Default)]
pub struct Config {
	doc: Option<toml::Value>,
}

impl Config {
	/// Reads and parses the config file; a bad or missing file means defaults.
	pub fn load() -> Self {
		let doc = std::fs::read_to_string(path()).ok().and_then(|text| match text.parse::<toml::Value>() {
			Ok(v) => Some(v),
			Err(e) => {
				eprintln!("undo: config {}: {e}", path().display());
				None
			}
		});
		Self { doc }
	}

	fn table(&self) -> Option<&toml::Table> {
		self.doc.as_ref().and_then(toml::Value::as_table)
	}

	fn str(&self, key: &str) -> Option<&str> {
		self.table()?.get(key)?.as_str()
	}

	fn uint(&self, key: &str) -> Option<u64> {
		self.table()?.get(key)?.as_integer().filter(|n| *n >= 0).map(|n| n as u64)
	}

	/// A size may be a TOML integer (bytes) or a string like `"4 MiB"`.
	fn size(&self, key: &str) -> Option<u64> {
		let v = self.table()?.get(key)?;
		v.as_integer().filter(|n| *n >= 0).map(|n| n as u64).or_else(|| v.as_str().and_then(parse_size))
	}

	fn boolean(&self, key: &str) -> Option<bool> {
		self.table()?.get(key)?.as_bool()
	}

	fn list(&self, key: &str) -> Option<Vec<String>> {
		self.table()?
			.get(key)?
			.as_array()
			.map(|a| a.iter().filter_map(toml::Value::as_str).map(str::to_string).collect())
	}

	/// Whether a key is explicitly present in the file.
	fn has(&self, key: &str) -> bool {
		self.table().is_some_and(|t| t.contains_key(key))
	}

	pub fn data_dir(&self) -> PathBuf {
		if let Some(v) = env_str("UNDO_DATA_DIR") {
			return expand_home(&v);
		}
		if let Some(v) = self.str("data_dir").filter(|s| !s.is_empty()) {
			return expand_home(v);
		}
		let base = env_str("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local").join("share"));
		base.join("undo")
	}

	pub fn keep(&self) -> usize {
		env_uint("UNDO_KEEP")
			.filter(|n| *n > 0)
			.or_else(|| self.uint("keep").filter(|n| *n > 0))
			.unwrap_or(30) as usize
	}

	pub fn max_store(&self) -> u64 {
		env_size("UNDO_MAX_STORE")
			.filter(|n| *n > 0)
			.or_else(|| self.size("max_store").filter(|n| *n > 0))
			.unwrap_or(1 << 30)
	}

	pub fn max_bytes(&self) -> u64 {
		env_size("UNDO_MAX_BYTES")
			.filter(|n| *n > 0)
			.or_else(|| self.size("max_bytes").filter(|n| *n > 0))
			.unwrap_or(256 << 20)
	}

	/// Zero means "no limit", matching the shim's reading of the setting.
	pub fn min_free(&self) -> u64 {
		env_size("UNDO_MIN_FREE").or_else(|| self.size("min_free")).unwrap_or(2 << 30)
	}

	/// Zero means "no limit"; the default follows the store budget.
	pub fn max_session(&self) -> u64 {
		env_size("UNDO_MAX_SESSION")
			.or_else(|| self.size("max_session"))
			.unwrap_or_else(|| self.max_store() / 2)
	}

	pub fn default_ignore(&self) -> bool {
		env_bool("UNDO_DEFAULT_IGNORE").or_else(|| self.boolean("default_ignore")).unwrap_or(true)
	}

	pub fn ignore(&self) -> Vec<String> {
		env_list("UNDO_IGNORE").or_else(|| self.list("ignore")).unwrap_or_default()
	}

	pub fn ignore_commands(&self) -> Vec<String> {
		env_list("UNDO_IGNORE_COMMANDS")
			.or_else(|| self.list("ignore_commands"))
			.unwrap_or_else(|| vec!["undo".to_string()])
	}

	pub fn debug(&self) -> bool {
		env_bool("UNDO_DEBUG").or_else(|| self.boolean("debug")).unwrap_or(false)
	}

	pub fn capture_shell(&self) -> bool {
		env_bool("UNDO_CAPTURE_SHELL").or_else(|| self.boolean("capture_shell")).unwrap_or(false)
	}

	pub fn lib(&self) -> Option<PathBuf> {
		env_str("UNDO_LIB")
			.or_else(|| self.str("lib").filter(|s| !s.is_empty()).map(str::to_string))
			.map(PathBuf::from)
	}

	/// Effective shim settings as environment pairs, for `undo run` and the
	/// shell hooks. Existing environment values are never replaced.
	pub fn shim_pairs(&self) -> Vec<(&'static str, String)> {
		let mut out = Vec::new();
		let mut push = |key: &'static str, value: String| {
			if !env::var_os(key).is_some_and(|v| !v.is_empty()) {
				out.push((key, value));
			}
		};
		push("UNDO_IGNORE", self.ignore().join(":"));
		push("UNDO_DEFAULT_IGNORE", (self.default_ignore() as u8).to_string());
		push("UNDO_IGNORE_COMMANDS", self.ignore_commands().join(":"));
		push("UNDO_MAX_BYTES", self.max_bytes().to_string());
		push("UNDO_MAX_STORE", self.max_store().to_string());
		push("UNDO_MAX_SESSION", self.max_session().to_string());
		push("UNDO_MIN_FREE", self.min_free().to_string());
		push("UNDO_DEBUG", (self.debug() as u8).to_string());
		out
	}

	/// Shell-ready assignments for the values the hooks need.
	///
	/// Only keys the user has not already set are emitted, so the hook can
	/// just `eval` this and keep existing environment overrides.
	pub fn to_shell(&self, fish: bool) -> String {
		let mut out = String::new();
		for (key, value) in self.shim_pairs() {
			self.emit(&mut out, fish, key, &value);
		}
		self.emit(&mut out, fish, "UNDO_DATA_DIR", &self.data_dir().to_string_lossy());
		self.emit(&mut out, fish, "UNDO_KEEP", &self.keep().to_string());
		if self.has("lib") {
			if let Some(lib) = self.lib() {
				self.emit(&mut out, fish, "UNDO_LIB", &lib.to_string_lossy());
			}
		}
		if self.capture_shell() {
			self.emit(&mut out, fish, "UNDO_CAPTURE_SHELL", "1");
		}
		out
	}

	fn emit(&self, out: &mut String, fish: bool, key: &str, value: &str) {
		if env::var_os(key).is_some_and(|v| !v.is_empty()) {
			return;
		}
		let quoted = format!("'{}'", value.replace('\'', "'\\''"));
		if fish {
			out.push_str(&format!("set -gx {key} {quoted}\n"));
		} else {
			out.push_str(&format!("export {key}={quoted}\n"));
		}
	}
}

fn home() -> PathBuf {
	env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_default()
}

/// Expands a leading `~/` the way the shell hooks and TOML users expect.
fn expand_home(p: &str) -> PathBuf {
	if let Some(rest) = p.strip_prefix("~/") {
		home().join(rest)
	} else {
		PathBuf::from(p)
	}
}

fn env_str(name: &str) -> Option<String> {
	env::var(name).ok().filter(|v| !v.is_empty())
}

fn env_uint(name: &str) -> Option<u64> {
	env_str(name).and_then(|v| v.parse().ok())
}

fn env_size(name: &str) -> Option<u64> {
	env_str(name).and_then(|v| parse_size(&v))
}

fn env_list(name: &str) -> Option<Vec<String>> {
	env_str(name).map(|v| v.split(':').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// False for the usual "off" spellings, true for any other set value.
fn env_bool(name: &str) -> Option<bool> {
	env_str(name).map(|v| !matches!(v.as_str(), "0" | "n" | "N" | "no" | "No" | "NO" | "false" | "False" | "FALSE"))
}

#[cfg(test)]
mod tests {
	use super::*;
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

	struct EnvGuard {
		key: &'static str,
		_lock: std::sync::MutexGuard<'static, ()>,
	}
	impl EnvGuard {
		fn new(key: &'static str, value: &str) -> Self {
			let lock = LOCK.lock().unwrap();
			env::set_var(key, value);
			Self { key, _lock: lock }
		}
	}
	impl Drop for EnvGuard {
		fn drop(&mut self) {
			env::remove_var(self.key);
		}
	}

	#[test]
	fn toml_values_and_env_precedence() {
		let dir = std::env::temp_dir().join(format!("undo-config-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let file = dir.join("undo.toml");
		std::fs::write(&file, "ignore = ['node_modules', '.cache']\nkeep = 7\ndebug = true\nmax_store = '4 KiB'\n").unwrap();
		let _guard = EnvGuard::new("UNDO_CONFIG", file.to_str().unwrap());

		let c = Config::load();
		assert_eq!(c.keep(), 7);
		assert_eq!(c.max_store(), 4096);
		assert_eq!(c.max_session(), 2048);
		assert!(c.debug());
		assert_eq!(c.ignore(), ["node_modules", ".cache"]);
		assert_eq!(c.ignore_commands(), ["undo"]);
		let shim = c.shim_pairs();
		assert!(shim.contains(&("UNDO_IGNORE", "node_modules:.cache".to_string())));
		assert!(shim.contains(&("UNDO_DEBUG", "1".to_string())));
		assert!(shim.contains(&("UNDO_MAX_SESSION", "2048".to_string())));

		env::set_var("UNDO_KEEP", "9");
		assert_eq!(Config::load().keep(), 9);
		env::remove_var("UNDO_KEEP");

		env::set_var("UNDO_MAX_BYTES", "2MiB");
		assert_eq!(Config::load().max_bytes(), 2 << 20);
		env::remove_var("UNDO_MAX_BYTES");

		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn shell_export_quotes_and_respects_env() {
		let dir = std::env::temp_dir().join(format!("undo-config-shell-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let file = dir.join("undo.toml");
		std::fs::write(&file, "data_dir = '/tmp/a b'\nlib = '/tmp/lib undo.so'\nignore_commands = ['git status']\n").unwrap();
		let _guard = EnvGuard::new("UNDO_CONFIG", file.to_str().unwrap());
		env::set_var("UNDO_LIB", "/already/set");

		let sh = Config::load().to_shell(false);
		assert!(!sh.contains("UNDO_LIB"));
		assert!(sh.contains("UNDO_IGNORE_COMMANDS='git status'"));
		env::remove_var("UNDO_LIB");
		assert!(Config::load().to_shell(false).contains("export UNDO_LIB='/tmp/lib undo.so'"));

		let fish = Config::load().to_shell(true);
		assert!(fish.contains("set -gx UNDO_IGNORE_COMMANDS 'git status'"));
		assert!(fish.lines().all(|l| l.starts_with("set -gx ")));

		std::fs::remove_dir_all(&dir).unwrap();
	}
}
