#!/bin/sh
set -eu

ROOT=$(CDPATH= cd "$(dirname "$0")/.." && pwd)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' 0 HUP INT TERM

CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
HOME=$TMP/home
XDG_CONFIG_HOME=$TMP/config
PREFIX=$TMP/prefix
DESTDIR=$TMP/stage
BIN=$DESTDIR$PREFIX/bin/undo
RC=$HOME/.bashrc
mkdir -p "$HOME" "$TMP/work"

install_once() {
	printf 'y\n' | CARGO_HOME=$CARGO_HOME RUSTUP_HOME=$RUSTUP_HOME \
		HOME=$HOME XDG_CONFIG_HOME=$XDG_CONFIG_HOME SHELL=/bin/bash DESTDIR=$DESTDIR \
		"$ROOT/scripts/install.sh" --prefix "$PREFIX"
}

install_once
install_once

[ -x "$BIN" ]
[ -x "$DESTDIR$PREFIX/lib/undo/libundo.so" ]
[ -f "$DESTDIR$PREFIX/share/undo/undo.bash" ]
[ -f "$DESTDIR$PREFIX/share/zsh/site-functions/_undo" ]
[ -f "$DESTDIR$PREFIX/share/bash-completion/completions/undo" ]
[ -f "$DESTDIR$PREFIX/share/fish/vendor_completions.d/undo.fish" ]
VERSION=$(awk -F\" '/^version = "/ {print $2; exit}' "$ROOT/Cargo.toml")
"$BIN" --version | grep -F -x "undo $VERSION" >/dev/null
CFG=$XDG_CONFIG_HOME/undo/undo.toml
[ -f "$CFG" ]
grep -F -q 'ignore_commands = [' "$CFG"
printf '\n# user edit\n' >>"$CFG"
install_once
grep -F -x -q '# user edit' "$CFG"
[ "$(grep -F -x -c '# added by undo' "$RC")" -eq 1 ]
[ "$(grep -F -x -c "source \"$PREFIX/share/undo/undo.bash\"" "$RC")" -eq 1 ]
printf '# keep this user setting\n' >>"$RC"

HOME=$HOME XDG_DATA_HOME=$HOME/.local/share UNDO_HOOK=fish "$BIN" doctor >"$TMP/doctor"
grep -F '[ok  ] capture:' "$TMP/doctor" >/dev/null
grep -F '[ok  ] restore:' "$TMP/doctor" >/dev/null

printf 'before\n' >"$TMP/work/file"
(
	cd "$TMP/work"
	HOME=$HOME XDG_DATA_HOME=$HOME/.local/share "$BIN" run -- sh -c 'printf after > file'
)
[ "$(cat "$TMP/work/file")" = after ]
HOME=$HOME XDG_DATA_HOME=$HOME/.local/share "$BIN" --yes
[ "$(cat "$TMP/work/file")" = before ]

# the shim reads ignore_commands from the config, not just from env
IGNORE_HOME=$TMP/ignore-home
mkdir -p "$IGNORE_HOME/.config/undo" "$IGNORE_HOME/.local/share" "$TMP/ignore-work"
printf 'ignore_commands = ["sh"]\n' >"$IGNORE_HOME/.config/undo/undo.toml"
printf 'before\n' >"$TMP/ignore-work/file"
(
	cd "$TMP/ignore-work"
	HOME=$IGNORE_HOME XDG_CONFIG_HOME=$IGNORE_HOME/.config \
		XDG_DATA_HOME=$IGNORE_HOME/.local/share \
		UNDO_LIB=$DESTDIR$PREFIX/lib/undo/libundo.so \
		"$BIN" run -- sh -c 'printf after > file'
)
[ "$(cat "$TMP/ignore-work/file")" = after ]
HOME=$IGNORE_HOME XDG_CONFIG_HOME=$IGNORE_HOME/.config \
	XDG_DATA_HOME=$IGNORE_HOME/.local/share "$BIN" list \
	>"$TMP/ignore-list"
grep -F 'no sessions recorded' "$TMP/ignore-list" >/dev/null

HOME=$HOME SHELL=/bin/bash DESTDIR=$DESTDIR \
	"$ROOT/scripts/uninstall.sh" --prefix "$PREFIX"
HOME=$HOME SHELL=/bin/bash DESTDIR=$DESTDIR \
	"$ROOT/scripts/uninstall.sh" --prefix "$PREFIX"
[ ! -e "$BIN" ]
for file in \
	lib/undo/libundo.so \
	share/undo/undo.zsh \
	share/undo/undo.bash \
	share/undo/undo.fish \
	share/zsh/site-functions/_undo \
	share/bash-completion/completions/undo \
	share/fish/vendor_completions.d/undo.fish
do
	[ ! -e "$DESTDIR$PREFIX/$file" ]
done
! grep -F -x -q '# added by undo' "$RC"
! grep -F -x -q "source \"$PREFIX/share/undo/undo.bash\"" "$RC"
grep -F -x -q '# keep this user setting' "$RC"
[ -d "$HOME/.local/share/undo" ]
[ -f "$CFG" ]

FISH_HOME=$TMP/fish-home
FISH_CONFIG=$TMP/fish-config
FISH_PREFIX=$TMP/fish-prefix
printf 'y\n' | CARGO_HOME=$CARGO_HOME RUSTUP_HOME=$RUSTUP_HOME \
	HOME=$FISH_HOME XDG_CONFIG_HOME=$FISH_CONFIG SHELL=/usr/bin/fish \
	DESTDIR=$DESTDIR "$ROOT/scripts/install.sh" --prefix "$FISH_PREFIX"
FISH_RC=$FISH_CONFIG/fish/config.fish
grep -F -x -q "source \"$FISH_PREFIX/share/undo/undo.fish\"" "$FISH_RC"
if command -v fish >/dev/null 2>&1; then
	mkdir -p "$TMP/old-bin"
	printf '#!/bin/sh\nexit 0\n' >"$TMP/old-bin/undo"
	chmod +x "$TMP/old-bin/undo"
	HOME=$FISH_HOME XDG_CONFIG_HOME=$FISH_CONFIG \
		UNDO_LIB=$DESTDIR$FISH_PREFIX/lib/undo/libundo.so \
		PATH=$TMP/old-bin:$DESTDIR$FISH_PREFIX/bin:$PATH \
		fish --no-config -c "source \"$DESTDIR$FISH_PREFIX/share/undo/undo.fish\"; command -s undo" \
		>"$TMP/fish-undo-path"
	[ "$(cat "$TMP/fish-undo-path")" = "$DESTDIR$FISH_PREFIX/bin/undo" ]
	# fish eval must keep each config line separate: a list here breaks the store
	FISH_DATA_COUNT=$(HOME=$FISH_HOME XDG_CONFIG_HOME=$FISH_CONFIG \
		fish --no-config -c "source \"$DESTDIR$FISH_PREFIX/share/undo/undo.fish\"; echo (count \$UNDO_DATA_DIR)")
	[ "$FISH_DATA_COUNT" = 1 ]
fi
HOME=$FISH_HOME XDG_CONFIG_HOME=$FISH_CONFIG DESTDIR=$DESTDIR \
	"$ROOT/scripts/uninstall.sh" --prefix "$FISH_PREFIX"
! grep -F -x -q "source \"$FISH_PREFIX/share/undo/undo.fish\"" "$FISH_RC"

echo "tests/install.sh: ok"
