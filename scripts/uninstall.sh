#!/bin/sh
set -eu

usage() {
	cat <<'EOF'
usage: scripts/uninstall.sh [--prefix DIR]

Removes undo, its shim, hooks, completions, and hook lines added to shell
configuration files. Session history and ~/.config/undo/undo.toml are kept.
EOF
}

PREFIX=${PREFIX:-}
while [ $# -gt 0 ]; do
	case "$1" in
	--prefix)
		[ $# -ge 2 ] || { echo "uninstall.sh: --prefix needs a value" >&2; exit 2; }
		PREFIX=$2
		shift
		;;
	--prefix=*) PREFIX=${1#--prefix=} ;;
	-h | --help) usage; exit 0 ;;
	*) echo "uninstall.sh: unknown option: $1" >&2; exit 2 ;;
	esac
	shift
done

PREFIX=${PREFIX:-"$HOME/.local"}
case "$PREFIX" in
/*) ;;
*) echo "uninstall.sh: prefix must be an absolute path" >&2; exit 2 ;;
esac

say() { printf 'uninstall.sh: %s\n' "$*"; }
DEST=${DESTDIR:-}
DEST=${DEST%/}
for file in \
	"$DEST$PREFIX/bin/undo" \
	"$DEST$PREFIX/lib/undo/libundo.so" \
	"$DEST$PREFIX/share/undo/undo.zsh" \
	"$DEST$PREFIX/share/undo/undo.bash" \
	"$DEST$PREFIX/share/undo/undo.fish" \
	"$DEST$PREFIX/share/zsh/site-functions/_undo" \
	"$DEST$PREFIX/share/bash-completion/completions/undo" \
	"$DEST$PREFIX/share/fish/vendor_completions.d/undo.fish"
do
	rm -f "$file"
done

for dir in \
	"$DEST$PREFIX/share/undo" \
	"$DEST$PREFIX/lib/undo" \
	"$DEST$PREFIX/share/zsh/site-functions" \
	"$DEST$PREFIX/share/bash-completion/completions" \
	"$DEST$PREFIX/share/fish/vendor_completions.d" \
	"$DEST$PREFIX/bin"
do
	rmdir "$dir" 2>/dev/null || :
done

remove_hook() {
	rc=$1
	line=$2
	[ -f "$rc" ] || return 0
	grep -F -x -q "$line" "$rc" || return 0

	tmp=$rc.undo.$$.tmp
	out=$tmp.out
	trap 'rm -f "$tmp" "$out"' 0 HUP INT TERM
	cp -p "$rc" "$tmp" || { say "cannot prepare $rc"; return 1; }
	awk -v line="$line" -v marker="# added by undo" '
		$0 == marker {
			if (held != "") print held
			held = marker
			next
		}
		$0 == line && held == marker { held = ""; next }
		{ if (held != "") { print held; held = "" }; print }
		END { if (held != "") print held }
	' "$rc" >"$out" || { say "cannot read $rc"; return 1; }
	cat "$out" >"$tmp" || { say "cannot write $tmp"; return 1; }
	if [ -L "$rc" ]; then
		cat "$tmp" >"$rc" || { say "cannot update $rc"; return 1; }
		rm -f "$tmp"
	else
		mv "$tmp" "$rc" || { say "cannot update $rc"; return 1; }
	fi
	rm -f "$out"
	trap - 0 HUP INT TERM
	say "removed hook from $rc"
}

remove_hook "$HOME/.zshrc" "source \"$PREFIX/share/undo/undo.zsh\""
remove_hook "$HOME/.bashrc" "source \"$PREFIX/share/undo/undo.bash\""
remove_hook "${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish" "source \"$PREFIX/share/undo/undo.fish\""

say "removed installed files; session history and config were kept"
