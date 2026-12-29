#!/usr/bin/env bash
# Before adding the rig's tools, check that the AppImage or the installed program
# finds every library it needs: those it links (the loader's list, none
# "not found") and those it loads at run time for its window. Include both display
# backends and system fonts. Vulkan is optional
# because Rune can draw with the CPU on a bare desktop.
#
# Usage: libs.sh <AppImage or installed featherplay binary>
set -uo pipefail

image=${1:?usage: libs.sh <AppImage or installed featherplay binary>}
out=${OUT:-/rig/out}
if [ "$image" = /usr/bin/featherplay ]; then
    bin=$image
else
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    cp "$image" "$work/app.AppImage"
    chmod +x "$work/app.AppImage"
    (cd "$work" && ./app.AppImage --appimage-extract >/dev/null) || {
        echo "libs.sh: the AppImage didn't extract" >&2
        exit 1
    }
    bin=$work/squashfs-root/usr/bin/featherplay
fi

dlopened="libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libxcb.so.1 libxkbcommon.so.0
          libxkbcommon-x11.so.0 libwayland-client.so.0 libfontconfig.so.1 libfreetype.so.6"

has_library() {
    if [ "$bin" = /usr/bin/featherplay ]; then
        # The chroot's ldconfig cache can miss newly installed libraries. Ask
        # the loader itself, using the Python interpreter that runs PiSi.
        python -c 'import ctypes, sys; ctypes.CDLL(sys.argv[1])' "$1"
    else
        grep -q "^[[:space:]]*$1 " <<<"$cache"
    fi
}

{
    echo "# linked (the loader's list)"
    if command -v ldd >/dev/null; then
        list=$(ldd "$bin" 2>&1)
    else
        loader=$(ls /lib64/ld-linux-x86-64.so.2 /lib/ld-linux-aarch64.so.1 2>/dev/null | head -1)
        list=$("$loader" --list "$bin" 2>&1)
    fi
    echo "$list"
    echo "# loaded at run time"
    if [ "$bin" != /usr/bin/featherplay ]; then
        ldconfig=$(command -v ldconfig || echo /sbin/ldconfig)
        cache=$("$ldconfig" -p 2>/dev/null)
    fi
    for so in $dlopened; do
        if has_library "$so"; then
            echo "$so: found"
        else
            echo "$so: MISSING"
        fi
    done
} | tee "$out/libs.txt"
! grep -q 'not found\|MISSING' "$out/libs.txt"
