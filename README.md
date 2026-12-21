# undo

![demo](https://raw.githubusercontent.com/Elnix90/undo/main/assets/demo.gif)

Undo the filesystem changes made by your last shell command.
`undo` uses the shell hook installed with the project to record changes.

## Quick start

```sh
curl -fsSL https://raw.githubusercontent.com/Elnix90/undo/main/scripts/install.sh | sh
```

The installer builds undo and asks before adding its shell hook. Open a new
shell when it finishes. If you already have a checkout, run:

```sh
./scripts/install.sh
```

Both commands install the binary, capture shim, shell hooks, and completions.
The curl command downloads this project's source archive; no files are fetched
from the original Go project.

Then try:

```sh
undo
undo redo
```

To record one command without configuring a shell hook:

```sh
undo run -- touch ./undo-demo
undo
```

The default install location is `~/.local`. Override it with
`./scripts/install.sh --prefix /path/to/prefix`. Uninstall with
`./scripts/uninstall.sh`; it removes installed files and the hook it added,
but keeps your session history and config.

## Configuration

The installer writes a commented default to
`${XDG_CONFIG_HOME:-$HOME/.config}/undo/undo.toml` if you do not have one
yet. The CLI parses it once and the shell hooks export the effective values
as `UNDO_*` variables, which the Rust shim reads; both share this one parser.
Set `UNDO_CONFIG` to use a different file. Environment variables always win
over the file; run `undo config` to see the effective values.

```toml
ignore = ["node_modules", ".cache"]  # path components, or /absolute prefixes
default_ignore = true               # keep the built-in ignore list
ignore_commands = ["undo"]          # commands that are never captured
data_dir = "~/.local/share/undo"    # session store parent (sessions/ inside)
keep = 30                           # sessions retained by gc
max_store = "1GiB"                  # total store budget
max_bytes = "256MiB"                # largest single backup
max_session = "512MiB"              # per-session budget (0 = unlimited)
min_free = "2GiB"                   # free-space floor (0 = unlimited)
debug = false                       # log backup failures to stderr
capture_shell = false               # zsh: also capture shell redirections
# lib = "~/.local/lib/undo/libundo.so"
```

Sizes accept `B`, `K`, `M`, `G`, `T` suffixes (and `KiB`, `MiB`, …); bare
numbers are bytes. The same forms work in the matching `UNDO_*` variables.

The matching environment overrides are `UNDO_IGNORE`,
`UNDO_DEFAULT_IGNORE`, `UNDO_IGNORE_COMMANDS`, `UNDO_DATA_DIR`, `UNDO_KEEP`,
`UNDO_MAX_STORE`, `UNDO_MAX_BYTES`, `UNDO_MAX_SESSION`, `UNDO_MIN_FREE`,
`UNDO_DEBUG`, `UNDO_CAPTURE_SHELL`, and `UNDO_LIB`.

If you previously kept patterns in `~/.config/undo/ignore`, move them into
the `ignore` array; that file is no longer read.

## Requirements

- Linux
- Rust/Cargo
- Bash 5+, Zsh, or Fish for automatic shell capture

Cargo may download Rust crates on the first build. The shim, hooks, and
completions are bundled locally; installation does not fetch project files.
The Rust shim is adapted from MIT-licensed `undo-rs`; see `shim/LICENSE`.

## Development

```sh
mise run check
mise run install
mise run uninstall
```
