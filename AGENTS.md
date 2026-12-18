# AGENTS

Working guide for contributors and coding agents.

## Project layout

- `src/` - Rust CLI
- `shim/undo_shim.c` - Linux filesystem capture library
- `shell/` - Bash, Zsh, and Fish hooks
- `completions/` - shell completions
- `scripts/install.sh`, `scripts/uninstall.sh` - local install and removal
- `tests/install.sh` - install, capture/restore, and uninstall smoke test
- `.github/workflows/` - CI and tagged release workflows

## Build, test, lint

Requirements: Linux, Rust/Cargo, a C compiler, and a supported shell for
interactive capture.

```sh
cargo build --release --locked
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo fmt --check
tests/install.sh
for f in scripts/*.sh tests/*.sh; do sh -n "$f"; done
bash -n shell/undo.bash
zsh -n shell/undo.zsh
fish -n shell/undo.fish
shellcheck scripts/*.sh tests/*.sh   # when installed
```

## Install and uninstall

Run `./scripts/install.sh` from the repository checkout. It builds the CLI
and shim, installs those plus the bundled hooks and completions under
`~/.local`, and asks before adding one hook to the active shell's config.
Repeated runs do not add duplicate hook lines. Set `PREFIX` or pass
`--prefix DIR` to use another install prefix.

Run `./scripts/uninstall.sh` with the same prefix to remove installed files
and only the marked hook line. It intentionally keeps session history.

The installer uses only files in this repository; it does not fetch hooks,
completions, or the shim.

## Release

Update the version in `Cargo.toml`, run the checks above, and create a
`vX.Y.Z` tag. `.github/workflows/release.yml` runs for pushed version tags
and publishes the CLI binary. Full capture installation currently uses the
checkout and `scripts/install.sh`, which also builds the shim and installs
the hooks.

## Conventions and persistent rules

- Rust formatting is configured in `rustfmt.toml`; keep changes formatted.
- Installer, uninstaller, and smoke test use POSIX `sh` with `set -eu`.
  Shell hooks use their native Bash/Zsh/Fish syntax.
- Keep the shim, hooks, and completions local; do not add runtime downloads.
- Keep commits focused, with a short imperative subject and one logical
  change per commit.
- Never rewrite history. Push only when the user explicitly asks.
- Do not add planning/checklist files to the repository unless requested.
