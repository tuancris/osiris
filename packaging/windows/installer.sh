#!/usr/bin/env bash
# Packs osiris.exe and osiris_grammars.dll of a folder into target/dist: installer.sh X.Y.Z [folder, default target/release]
set -euo pipefail
cd "$(dirname "$0")/../.."
src="${2:-target/release}"; name="Osiris-$1-windows-x64-setup.exe"
grep -aqF "$1" "$src/osiris.exe" || { echo "$src/osiris.exe is not $1" >&2; exit 1; }
stage="$(mktemp -d)"; trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/packaging" "$stage/target/release" "$stage/target/dist" target/dist
cp -r packaging/windows "$stage/packaging/windows" 2>/dev/null; cp -r assets "$stage/assets"
cp LICENSE NOTICE THIRD_PARTY_LICENSES.md "$stage/" 
cp "$src/osiris.exe" "$src/osiris_grammars.dll" "$stage/target/release/"
(cd "$stage/packaging/windows" && MSYS2_ARG_CONV_EXCL='*' "/c/Program Files (x86)/NSIS/makensis.exe" /V2 "/DVERSION=$1" osiris.nsi)
cp "$stage/target/dist/$name" target/dist/
cd target/dist && sha256sum -b "$name" | tee "$name.sha256"
