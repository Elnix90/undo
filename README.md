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
but keeps your session history.

## Requirements

- Linux
- Rust/Cargo and a C compiler
- Bash 5+, Zsh, or Fish for automatic shell capture

Cargo may download Rust crates on the first build. The shim, hooks, and
completions are bundled locally; installation does not fetch project files.

## Development

```sh
mise run check
mise run install
mise run uninstall
```
