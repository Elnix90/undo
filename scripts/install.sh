#!/bin/sh
set -eu

usage() {
	cat <<'EOF'
usage: scripts/install.sh [--prefix DIR]

Builds and installs undo, the filesystem shim, shell hooks, and completions.
The default prefix is ~/.local. PREFIX and DESTDIR may also be set in the
environment. The installer asks whether to add the hook to your shell config.
EOF
}

say() { printf 'install.sh: %s\n' "$*"; }
fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }
read_answer() {
	if [ -t 0 ]; then
		IFS= read -r answer
	else
		IFS= read -r answer 2>/dev/null </dev/tty || IFS= read -r answer
	fi
}

case "$(uname -s)" in
Linux) ;;
*) fail "automatic capture currently requires Linux (LD_PRELOAD)" ;;
esac

case "$0" in
*/*) ROOT=$(CDPATH= cd "$(dirname "$0")/.." && pwd) ;;
*) ROOT=$PWD ;;
esac
if [ ! -f "$ROOT/shim/src/lib.rs" ]; then
	command -v curl >/dev/null 2>&1 || fail "curl is required for the one-line installer"
	command -v tar >/dev/null 2>&1 || fail "tar is required for the one-line installer"
	bootstrap=$(mktemp -d) || fail "cannot create a temporary directory"
	trap 'rm -rf "$bootstrap"' 0 HUP INT TERM
	say "downloading the project source"
	curl -fsSL -o "$bootstrap/source.tar.gz" \
		https://github.com/Elnix90/undo/archive/refs/heads/main.tar.gz ||
		fail "could not download the project source"
	tar -xzf "$bootstrap/source.tar.gz" -C "$bootstrap" ||
		fail "could not unpack the project source"
	source=$bootstrap/undo-main
	[ -f "$source/scripts/install.sh" ] || fail "source archive has an unexpected layout"
	if "$source/scripts/install.sh" "$@"; then
		exit 0
	else
		exit $?
	fi
fi

PREFIX=${PREFIX:-}
while [ $# -gt 0 ]; do
	case "$1" in
	--prefix)
		[ $# -ge 2 ] || { echo "install.sh: --prefix needs a value" >&2; exit 2; }
		PREFIX=$2
		shift
		;;
	--prefix=*) PREFIX=${1#--prefix=} ;;
	-h | --help) usage; exit 0 ;;
	*) echo "install.sh: unknown option: $1" >&2; exit 2 ;;
	esac
	shift
done

PREFIX=${PREFIX:-"$HOME/.local"}
case "$PREFIX" in
/*) ;;
*) echo "install.sh: prefix must be an absolute path" >&2; exit 2 ;;
esac
put() {
	src=$1
	dst=$2
	mode=$3
	mkdir -p "$(dirname "$dst")" || fail "cannot create $(dirname "$dst")"
	install -m "$mode" "$src" "$dst" || fail "cannot install $dst"
}

command -v cargo >/dev/null 2>&1 || fail "cargo is required"

say "building undo and the filesystem shim"
(cd "$ROOT" && cargo build --release --locked) || fail "cargo build failed"

DEST=${DESTDIR:-}
DEST=${DEST%/}
say "installing to $DEST$PREFIX"
put "$ROOT/target/release/undo" "$DEST$PREFIX/bin/undo" 755
put "$ROOT/target/release/libundo.so" "$DEST$PREFIX/lib/undo/libundo.so" 755
put "$ROOT/shell/undo.zsh" "$DEST$PREFIX/share/undo/undo.zsh" 644
put "$ROOT/shell/undo.bash" "$DEST$PREFIX/share/undo/undo.bash" 644
put "$ROOT/shell/undo.fish" "$DEST$PREFIX/share/undo/undo.fish" 644
put "$ROOT/completions/_undo" "$DEST$PREFIX/share/zsh/site-functions/_undo" 644
put "$ROOT/completions/undo.bash" "$DEST$PREFIX/share/bash-completion/completions/undo" 644
put "$ROOT/completions/undo.fish" "$DEST$PREFIX/share/fish/vendor_completions.d/undo.fish" 644

# The config is user-owned: install a commented default once, never overwrite.
CFG_DIR=${XDG_CONFIG_HOME:-$HOME/.config}/undo
CFG_FILE=$CFG_DIR/undo.toml
if [ -f "$CFG_FILE" ]; then
	say "keeping existing config at $CFG_FILE"
else
	put "$ROOT/config/undo.toml" "$CFG_FILE" 644
	say "installed default config at $CFG_FILE"
fi

script=
rc=
case "${SHELL:-}" in
*zsh) script=undo.zsh; rc=$HOME/.zshrc ;;
*bash) script=undo.bash; rc=$HOME/.bashrc ;;
*fish)
	script=undo.fish
	rc=${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish
	;;
esac

if [ -z "$script" ]; then
	printf 'Choose a shell hook to configure (bash/zsh/fish, or blank to skip): '
	if ! read_answer; then
		say "no input available; hooks are in $PREFIX/share/undo"
		exit 0
	fi
	case "$choice" in
	bash) script=undo.bash; rc=$HOME/.bashrc ;;
	zsh) script=undo.zsh; rc=$HOME/.zshrc ;;
	fish)
		script=undo.fish
		rc=${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish
		;;
	*)
		say "no hook added; hooks are in $PREFIX/share/undo"
		exit 0
		;;
	esac
fi

line="source \"$PREFIX/share/undo/$script\""
marker="# added by undo"
printf 'Add the undo hook to %s? [Y/n] ' "$rc"
if read_answer; then
	:
else
	answer=n
fi
case "$answer" in
'' | y | Y | yes | YES | Yes)
	mkdir -p "$(dirname "$rc")" || fail "cannot create $(dirname "$rc")"
	if [ -f "$rc" ] && grep -F -x -q "$line" "$rc"; then
		say "hook already present in $rc"
	else
		printf '\n%s\n%s\n' "$marker" "$line" >>"$rc" || fail "cannot update $rc"
		say "added hook to $rc"
	fi
	;;
*)
	say "not added; add this line to $rc when ready:"
	say "  $line"
	;;
esac

say "installed. Open a new shell, then run 'undo doctor'."
