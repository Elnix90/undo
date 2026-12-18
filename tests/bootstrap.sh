#!/bin/sh
set -eu

ROOT=$(CDPATH= cd "$(dirname "$0")/.." && pwd)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' 0 HUP INT TERM

mkdir -p "$TMP/source/undo-main" "$TMP/fakebin" "$TMP/outside"
cp "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$TMP/source/undo-main/"
cp -R "$ROOT/src" "$ROOT/shim" "$ROOT/shell" "$ROOT/completions" "$ROOT/scripts" "$TMP/source/undo-main/"
tar -czf "$TMP/source.tar.gz" -C "$TMP/source" undo-main
cat >"$TMP/fakebin/curl" <<'EOF'
#!/bin/sh
while [ $# -gt 0 ]; do
	case "$1" in
	-o) shift; output=$1 ;;
	esac
	shift
done
cp "$UNDO_TEST_ARCHIVE" "$output"
EOF
chmod +x "$TMP/fakebin/curl"

(
	cd "$TMP/outside"
	cat "$ROOT/scripts/install.sh" |
		PATH="$TMP/fakebin:$PATH" UNDO_TEST_ARCHIVE="$TMP/source.tar.gz" HOME=$TMP/home sh -s -- --help
) >"$TMP/bootstrap-help"
grep -F 'usage: scripts/install.sh [--prefix DIR]' "$TMP/bootstrap-help" >/dev/null

echo "tests/bootstrap.sh: ok"
