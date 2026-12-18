# undo

Undo the filesystem changes made by your last shell command. On Linux,
`undo` uses the shell hook installed with the project to record changes.

## Quick start

From a project checkout, run:

```sh
./scripts/install.sh
```

The installer builds and installs the binary, capture shim, shell hooks, and
completions from files in this repository. It asks before adding the hook to
your Bash, Zsh, or Fish configuration. Open a new shell, then try:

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
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo fmt --check
tests/install.sh
```

See `AGENTS.md` for repository conventions and release steps.

## License

MIT. See `LICENSE`.
