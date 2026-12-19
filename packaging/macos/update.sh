#!/bin/sh
# Invoked with positional arguments by the running Osiris bundle.
set -eu
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
app=$2
case "$1" in
prepare)
    image=$3
    version=$4
    stage=$5
    mount="$stage/volume"
    mkdir "$mount"
    hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mount" "$image" >/dev/null
    trap 'hdiutil detach "$mount" -quiet || hdiutil detach -force "$mount" -quiet' EXIT
    src="$mount/Osiris.app"
    [ -d "$src" ] && [ ! -L "$src" ] || exit 1
    ditto "$src" "$stage/Osiris.app"
    new="$stage/Osiris.app"
    codesign --verify --strict --deep "$new"
    plist="$new/Contents/Info.plist"
    [ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$plist")" = io.github.tuancris.osiris ]
    [ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$plist")" = "$version" ]
    [ -x "$new/Contents/MacOS/osiris" ]
    team=$(codesign -dv "$app" 2>&1 | sed -n 's/^TeamIdentifier=//p')
    case "$team" in
        'not set') ;; # Local ad-hoc builds rely on the release digest.
        '') exit 1 ;;
        *) codesign --verify -R="anchor apple generic and certificate leaf[subject.OU] = \"$team\"" "$new" ;;
    esac
    ;;
replace)
    stage=$3
    pid=$4
    case "$stage" in "${app%/*}"/.osiris-update-*) ;; *) exit 1 ;; esac
    [ -d "$stage/Osiris.app" ] && [ ! -e "$stage/previous.app" ] || exit 1
    n=0
    while kill -0 "$pid" 2>/dev/null; do
        n=$((n+1))
        [ "$n" -lt 300 ] || exit 1
        sleep .2
    done
    if mv "$app" "$stage/previous.app"; then
        if mv "$stage/Osiris.app" "$app" && open "$app"; then
            rm -rf "$stage/previous.app"
            rmdir "$stage/volume" "$stage" || true
            exit 0
        fi
        if [ -e "$app" ]; then mv "$app" "$stage/failed.app"; fi
        mv "$stage/previous.app" "$app"
    fi
    open "$app"
    osascript -e 'display alert "Osiris update failed" message "The previous version was restored."'
    ;;
*) exit 1 ;;
esac
