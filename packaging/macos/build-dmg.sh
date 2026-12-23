#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

arch="${1:-$(uname -m)}"
case "$arch" in
    arm64) targets=(aarch64-apple-darwin) ;;
    x86_64) targets=(x86_64-apple-darwin) ;;
    universal) targets=(aarch64-apple-darwin x86_64-apple-darwin) ;;
    *) echo "Usage: $0 [arm64|x86_64|universal]" >&2; exit 2 ;;
esac

dmgbuild_bin="${DMGBUILD_BIN:-dmgbuild}"
if ! command -v "$dmgbuild_bin" >/dev/null; then
    echo 'Install dmgbuild and set DMGBUILD_BIN to its executable path.' >&2
    exit 1
fi

# Keep the deployment target in sync with the bundle and verify it on the finished binary.
export MACOSX_DEPLOYMENT_TARGET=11.0
metadata="$(cargo metadata --locked --no-deps --format-version=1)"
target_dir="$(python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])' <<<"$metadata")"
version="$(python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "osiris"))' <<<"$metadata")"

bins=()
for target in "${targets[@]}"; do
    # The release workflow compiles each architecture in its own job and passes the binaries in.
    if [[ -n "${OSIRIS_SLICES:-}" ]]; then
        bins+=("$OSIRIS_SLICES/$target")
        continue
    fi
    build_args=(--release --locked -p osiris)
    if [[ "$(rustc -vV | sed -n 's/^host: //p')" == "$target" ]]; then
        cargo build "${build_args[@]}"
        bins+=("$target_dir/release/osiris")
    else
        cargo build "${build_args[@]}" --target "$target"
        bins+=("$target_dir/$target/release/osiris")
    fi
done

work="$(mktemp -d -t osiris-dmg)"
trap 'rm -rf "$work"' EXIT
app="$work/Osiris.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" dist
if (( ${#bins[@]} == 2 )); then
    lipo -create "${bins[@]}" -output "$contents/MacOS/osiris"
else
    cp "${bins[0]}" "$contents/MacOS/osiris"
fi
if otool -L "$contents/MacOS/osiris" | grep -E '^[[:space:]]+/(opt/homebrew|usr/local)/'; then
    echo 'Unexpected local library dependency in Osiris.' >&2
    exit 1
fi
for slice in $(lipo -archs "$contents/MacOS/osiris"); do
    if ! xcrun vtool -arch "$slice" -show-build "$contents/MacOS/osiris" | grep -Eq '^[[:space:]]+minos 11\.0$'; then
        echo "Unexpected macOS deployment target for $slice." >&2
        exit 1
    fi
done
chmod 755 "$contents/MacOS/osiris"
cp packaging/macos/Info.plist "$contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"
plutil -replace CFBundleVersion -string "${version%%-*}" "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
printf 'APPL????' > "$contents/PkgInfo"
cp assets/osiris.icns "$contents/Resources/osiris.icns"
cp LICENSE NOTICE THIRD_PARTY_LICENSES.md "$contents/Resources/"

identity="${MACOS_SIGN_IDENTITY:--}"
if [[ "$identity" == "-" ]]; then
    codesign --force --sign - "$app"
else
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict --verbose=2 "$app"
swift packaging/macos/dmg-background.swift "$work/background.png"
"$dmgbuild_bin" -s packaging/macos/dmg-layout.py \
    -D "app=$app" -D "background=$work/background.png" -D "icon=$contents/Resources/osiris.icns" \
    Osiris "$work/Osiris.dmg"
hdiutil verify -quiet "$work/Osiris.dmg"

dmg="dist/Osiris-$version-macos-$arch.dmg"
mv "$work/Osiris.dmg" "$dmg"
for previous in dist/Osiris-*-macos-{arm64,x86_64,universal}.dmg; do
    if [[ -f "$previous" && "$previous" != "$dmg" ]]; then
        rm -- "$previous"
    fi
done
printf '\n%s\n' "$dmg"
shasum -a 256 "$dmg"
