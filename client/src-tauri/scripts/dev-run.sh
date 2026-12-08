#!/bin/sh
# Cargo runner (see ../.cargo/config.toml): signs dev builds with the local "Desk Dev"
# certificate before running them, so every rebuild keeps the same code identity and the
# Keychain stops asking for the login password after each rebuild. Unsigned if the
# certificate isn't installed (e.g. CI, other machines).
IDENTITY="Desk Dev"
if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"$IDENTITY\""; then
  codesign --force --sign "$IDENTITY" --identifier fi.kimia.desk "$1" 2>/dev/null ||
    echo "dev-run: codesign failed, running unsigned" >&2
fi
exec "$@"
