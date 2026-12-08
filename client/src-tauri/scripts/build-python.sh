#!/usr/bin/env bash
# Builds the backtest runtime the app bundles: resources/python = pinned CPython + wheels from
# python/requirements.txt + kimia_bt, trimmed and signed (hardened runtime) for notarization.
# Release: APPLE_SIGNING_IDENTITY must name an identity in the keychain. Locally it signs ad-hoc.
# Use: scripts/build-python.sh   (then `bun tauri build --config src-tauri/tauri.release.conf.json`)
set -euo pipefail

PBS_RELEASE=20261201
PBS_FILE="cpython-3.13.18+${PBS_RELEASE}-aarch64-apple-darwin-install_only_stripped.tar.gz"
PBS_SHA256=268742d897c489ab565f7d6d00079ddf27cf5960abae4901dfb9abe51a774474
PBS_URL="https://github.com/astral-sh/python-build-standalone/releases/download/${PBS_RELEASE}/${PBS_FILE/+/%2B}"

HERE="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$HERE/resources/python"
SITE="$OUT/lib/python3.13/site-packages"
IDENTITY="${APPLE_SIGNING_IDENTITY:--}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "== CPython $PBS_FILE"
curl -fsSL -o "$WORK/python.tgz" "$PBS_URL"
echo "$PBS_SHA256  $WORK/python.tgz" | shasum -a 256 -c -
rm -rf "$OUT" && mkdir -p "$(dirname "$OUT")"
tar -xzf "$WORK/python.tgz" -C "$(dirname "$OUT")"

echo "== wheels"
"$OUT/bin/python3" -I -m pip install --quiet --no-cache-dir --disable-pip-version-check \
  --only-binary :all: --require-hashes --no-deps --no-compile -r "$HERE/python/requirements.txt"
cp -R "$HERE/python/kimia_bt" "$SITE/"

echo "== trim"  # GUI, tests, build files, pip: nothing a backtest imports. bin/python3 is
                # statically linked, so libpython3.13.dylib is unused.
L="$OUT/lib/python3.13"
rm -rf "$OUT/include" "$OUT/share" "$OUT/lib/pkgconfig" "$OUT"/lib/tcl* "$OUT"/lib/tk* \
  "$OUT"/lib/itcl* "$OUT"/lib/thread* "$OUT"/lib/libtcl* \
  "$OUT"/lib/libpython3.13.dylib "$L"/config-3.13-darwin \
  "$L/test" "$L/idlelib" "$L/tkinter" "$L/turtledemo" "$L/ensurepip" "$L/lib2to3" \
  "$L"/lib-dynload/_tkinter* "$SITE"/pip "$SITE"/pip-*.dist-info
find "$OUT/bin" -mindepth 1 ! -name python3.13 -delete  # pip scripts + symlinks (bundler copies those)
mv "$OUT/bin/python3.13" "$OUT/bin/python3"
find "$SITE" -type d -name tests -prune -exec rm -rf {} +
find "$OUT" -type d -name __pycache__ -prune -exec rm -rf {} +

echo "== sign ($IDENTITY)"  # inside out: every Mach-O library, then the interpreter
TS=--timestamp; [[ "$IDENTITY" == "-" ]] && TS=--timestamp=none  # no Apple timestamp ad-hoc
find "$OUT" -type f \( -name '*.so' -o -name '*.dylib' \) -print0 |
  xargs -0 codesign --force --options runtime "$TS" --sign "$IDENTITY"
codesign --force --options runtime "$TS" --sign "$IDENTITY" \
  --entitlements "$HERE/python.entitlements" "$OUT/bin/python3"

echo "== check"
"$OUT/bin/python3" -I -B -c "import kimia_bt.engine, numpy, pandas, jedi_language_server.server; print('ok', numpy.__version__, pandas.__version__)"
du -sh "$OUT"
