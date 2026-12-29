#!/usr/bin/env bash
# Runs the AppImage/package rig in a distribution's container with Docker: optionally brings
# the system fully up to date (packages.sh upgrade, on by default via RIG_UPGRADE=1), installs
# the runtime packages (packages.sh runtime), checks the AppImage finds its libraries with only
# those (libs.sh), adds the rig's own and a sound server (packages.sh rig, sound), installs
# featherplay's .deb (Ubuntu, Debian), .rpm (Fedora, openSUSE) or .pisi (Pisi Linux, package test only)
# from <rig>/release with the system's package manager (package.sh install), takes the
# container off the network, runs the tests (run.sh; with the package, its `package` test too)
# as an unprivileged user, and removes the package again (package.sh remove). Everything they
# write ends up in <rig>/out. The container is removed afterwards.
#
# Exit codes:
#   0  all tests passed
#   1  featherplay test or package check failed
#   2  mirror, repository or registry unreachable (network/infrastructure, not our fault)
#   3  upstream system upgrade failed before featherplay ran
#
# Usage: container.sh <image> <rig dir>
#   <image>    ubuntu:22.04, ubuntu:latest, debian:12, debian:stable, fedora:36, fedora:latest,
#              archlinux:latest, opensuse/leap:16.0, opensuse/tumbleweed:latest, or the digest
#              in packaging/linux/pisi/image (any container whose /etc/os-release ID is ubuntu,
#              debian, fedora, arch, opensuse-leap, opensuse-tumbleweed or pisilinux)
#   <rig dir>  the layout run.sh describes, mounted at /rig
# Env:
#   RIG_UPGRADE=1 (default)  run packages.sh upgrade before testing; 0 leaves base untouched
#   RIG_NO_PULL=0 (default)  set to 1 to skip docker pull (for locally built test images)
set -uo pipefail

image=${1:?usage: container.sh <image> <rig dir>}
rig=$(cd "${2:?rig dir}" && pwd)
upgrade=${RIG_UPGRADE:-1}
no_pull=${RIG_NO_PULL:-0}
name=fp-rig-appimage-$$
arch=$(uname -m)
mkdir -p "$rig/out"
# The test user writes here; its uid inside isn't ours outside.
chmod 777 "$rig/out"

set_stage() {
    printf '%s\n' "$1" >"$rig/out/stage.txt"
}

is_mirror_error() {
    local file=$1
    [ -f "$file" ] || return 1
    grep -Eiq \
        'Could not resolve|Temporary failure resolving|Name or service not known|Failed to fetch|Connection timed out|Connection refused|Cannot download|Errors during downloading metadata|Cannot prepare internal mirrorlist|Could not connect|Couldn.t connect to server|SSL connect error|HTTP Error 50[0-9]|502 Bad Gateway|503 Service Unavailable|504 Gateway Timeout|URLError|urlopen error|socket\.timeout|TimeoutError|Failed to retrieve|failed retrieving file|unable to retrieve|Transfer closed|Operation too slow|Connection reset by peer|Network is unreachable|No route to host|Could not fetch|Failed to synchronize|Error: Failed to download metadata|Download \(curl\) error|Timeout exceeded when accessing|Valid metadata not found|File .* not found on medium|Error retrieving|Empty destination in URI|Repository .* is invalid' \
        "$file"
}

write_system() {
    cat >"$rig/out/system.txt" <<EOF
image=$image
digest=$digest
image_date=$image_date
os_id=$os_id
os_pretty=$os_pretty
os_version=$os_version
arch=$arch
upgrade=$upgrade
EOF
}

prepend_header() {
    local append_pkg=${1:-0}
    local up_summary header tmp
    # Make container-written files readable before reading them on the host (tester's uid
    # inside the container may differ from the host's, and files can be owner-only).
    docker exec "$name" chmod -R a+rX /rig/out >/dev/null 2>&1 || true
    up_summary=$(cat "$rig/out/upgrade-summary.txt" 2>/dev/null || echo "not recorded")
    header="# $os_pretty ($arch) | image: $image | digest: $digest | image_date: $image_date | upgrade: $up_summary"
    tmp=$(mktemp)
    printf '%s\n' "$header" >"$tmp"
    [ -f "$rig/out/results.txt" ] && cat "$rig/out/results.txt" >>"$tmp"
    if [ "$append_pkg" = 1 ] && [ -f "$rig/out/pkg-results.txt" ]; then
        cat "$rig/out/pkg-results.txt" >>"$tmp"
    fi
    chmod a+r "$tmp" 2>/dev/null || true
    mv -f "$tmp" "$rig/out/results.txt"
}

digest=unknown
image_date=unknown
os_id=unknown
os_pretty=$image
os_version=unknown

if [ "$no_pull" != 1 ]; then
    pull_ok=0
    for attempt in 1 2 3; do
        if docker pull -q "$image" >"$rig/out/pull.log" 2>&1; then
            pull_ok=1
            break
        fi
        [ "$attempt" -lt 3 ] && sleep $((attempt * 5))
    done
    if [ "$pull_ok" != 1 ]; then
        write_system
        set_stage mirror
        echo "FAIL pull: could not pull $image (pull.log)" >"$rig/out/results.txt"
        prepend_header
        tail -n 20 "$rig/out/pull.log" >&2
        exit 2
    fi
fi

digest=$(docker image inspect --format '{{if .RepoDigests}}{{index .RepoDigests 0}}{{else}}{{.Id}}{{end}}' "$image" 2>/dev/null || echo unknown)
image_date=$(docker image inspect --format '{{.Created}}' "$image" 2>/dev/null | cut -dT -f1)
[ -n "$image_date" ] || image_date=unknown

cleanup() {
    # The test user's uid inside the container may differ from the host's, and files
    # written by the app or rig can be owner-only: make everything in /rig/out readable
    # in every exit path before the container goes.
    docker exec "$name" chmod -R a+rX /rig/out >/dev/null 2>&1 || true
    docker rm -f "$name" >/dev/null 2>&1
}
trap cleanup EXIT
docker run -d --name "$name" -v "$rig:/rig" -e OUT=/rig/out "$image" sleep infinity >/dev/null || {
    write_system
    set_stage upgrade
    exit 3
}
in_box() { docker exec "$name" "$@"; }

os_id=$(in_box sh -c '. /etc/os-release && printf "%s" "$ID"' 2>/dev/null || echo unknown)
os_pretty=$(in_box sh -c '. /etc/os-release && printf "%s" "${PRETTY_NAME:-$ID}"' 2>/dev/null || echo "$image")
os_version=$(in_box sh -c '. /etc/os-release && printf "%s" "${VERSION_ID:-rolling}"' 2>/dev/null || echo unknown)
write_system

if [ "$os_id" = pisilinux ]; then
    # PiSi needs the system bus to run package hooks.
    if ! in_box service dbus start >"$rig/out/dbus.log" 2>&1; then
        set_stage upgrade
        echo "FAIL upgrade: dbus did not start in $os_pretty (dbus.log)" >"$rig/out/results.txt"
        prepend_header
        exit 3
    fi
fi

if [ "$upgrade" = 1 ]; then
    if ! in_box bash /rig/scripts/packages.sh upgrade; then
        if is_mirror_error "$rig/out/upgrade.log"; then
            set_stage mirror
            echo "FAIL mirror: repository or mirror unreachable while upgrading $os_pretty (upgrade.log)" >"$rig/out/results.txt"
            prepend_header
            exit 2
        fi
        set_stage upgrade
        echo "FAIL upgrade: $os_pretty failed to upgrade before featherplay ran (upgrade.log)" >"$rig/out/results.txt"
        prepend_header
        exit 3
    fi
    # Re-read os-release in case the upgrade updated the point release string.
    os_pretty=$(in_box sh -c '. /etc/os-release && printf "%s" "${PRETTY_NAME:-$ID}"' 2>/dev/null || echo "$os_pretty")
    os_version=$(in_box sh -c '. /etc/os-release && printf "%s" "${VERSION_ID:-rolling}"' 2>/dev/null || echo "$os_version")
    write_system
else
    printf 'skipped (untouched baseline image)\n' >"$rig/out/upgrade-summary.txt"
    if [ "$os_id" = pisilinux ]; then
        if ! in_box pisi ur beta >"$rig/out/upgrade.log" 2>&1; then
            set_stage mirror
            echo "FAIL mirror: pisi ur beta failed on baseline image (upgrade.log)" >"$rig/out/results.txt"
            prepend_header
            exit 2
        fi
    fi
fi

status=0
fail_stage=ok
record_fail() {
    status=1
    [ "$fail_stage" = ok ] && fail_stage=$1
}

if [ "$os_id" = pisilinux ]; then
    # Install nothing else until featherplay's package and libraries are checked.
    tests=
else
    if ! in_box bash /rig/scripts/packages.sh runtime; then
        if is_mirror_error "$rig/out/packages-runtime.log"; then
            set_stage mirror
            echo "FAIL mirror: mirror unreachable while installing runtime packages (packages-runtime.log)" >"$rig/out/results.txt"
            prepend_header
            exit 2
        fi
        set_stage packages
        echo "FAIL packages: $image runtime packages did not install (packages-runtime.log)" >"$rig/out/results.txt"
        prepend_header
        exit 1
    fi
    tests=${RIG_APPIMAGE_TESTS:-start play update}
    if ! in_box bash /rig/scripts/libs.sh "/rig/release/featherplay-$arch.AppImage"; then
        echo "container.sh: $image: the AppImage misses libraries with the runtime packages alone (libs.txt)" >&2
        record_fail libs
    fi
    if ! in_box bash /rig/scripts/packages.sh rig; then
        if is_mirror_error "$rig/out/packages-rig.log"; then
            set_stage mirror
            echo "FAIL mirror: mirror unreachable while installing rig packages (packages-rig.log)" >"$rig/out/results.txt"
            prepend_header
            exit 2
        fi
        set_stage packages
        echo "FAIL packages: $image rig packages did not install (packages-rig.log)" >"$rig/out/results.txt"
        prepend_header
        exit 1
    fi
    # Without a sound server run.sh skips the playback test, and says so.
    if ! in_box bash /rig/scripts/packages.sh sound; then
        echo "container.sh: $image: no sound server installed; the playback test is skipped" >&2
    fi
fi

# The package for this distribution and architecture, if the rig has one (Arch: none).
deb_arch=amd64
[ "$arch" = aarch64 ] && deb_arch=arm64
pkg=
case $os_id in
ubuntu | debian) pkg=$(cd "$rig/release" && ls featherplay_*_"$deb_arch".deb 2>/dev/null | head -1) ;;
fedora | opensuse-leap | opensuse-tumbleweed) pkg=$(cd "$rig/release" && ls featherplay-*."$arch".rpm 2>/dev/null | head -1) ;;
pisilinux)
    files=("$rig"/release/featherplay-*."$arch".pisi)
    if [ "${#files[@]}" = 1 ] && [ -f "${files[0]}" ]; then
        pkg=${files[0]##*/}
    else
        set_stage install
        echo "FAIL install: missing featherplay-*.$arch.pisi in release dir" >"$rig/out/results.txt"
        prepend_header
        exit 1
    fi
    ;;
esac

if [ -n "$pkg" ]; then
    if ! in_box bash /rig/scripts/package.sh install "/rig/release/$pkg"; then
        if is_mirror_error "$rig/out/pkg-install.txt"; then
            set_stage mirror
            echo "FAIL mirror: mirror unreachable while installing $pkg (pkg-install.txt)" >"$rig/out/results.txt"
            prepend_header
            exit 2
        fi
        echo "container.sh: $image: $pkg did not install as it should (pkg-results.txt)" >&2
        record_fail install
    fi
    # Installed, even with a check failed: run it and remove it.
    if in_box test -x /usr/bin/featherplay; then
        if [ "$os_id" = pisilinux ]; then
            in_box bash /rig/scripts/libs.sh /usr/bin/featherplay || record_fail libs
            # Skip the chroot's system.base bootstrap here too (see package.sh).
            if ! in_box pisi it --ignore-safety -y xorg-server-xvfb >"$rig/out/packages-rig.log" 2>&1; then
                if is_mirror_error "$rig/out/packages-rig.log"; then
                    set_stage mirror
                    echo "FAIL mirror: mirror unreachable while installing xorg-server-xvfb (packages-rig.log)" >"$rig/out/results.txt"
                    prepend_header
                    exit 2
                fi
                record_fail packages
            fi
        fi
        tests="$tests package"
    elif [ -z "$tests" ]; then
        cat "$rig/out/pkg-results.txt" >"$rig/out/results.txt" 2>/dev/null || true
        prepend_header
        set_stage "$fail_stage"
        exit 1
    fi
fi

in_box sh -c 'mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix'
in_box sh -c 'PATH="$PATH:/usr/sbin:/sbin" useradd -m tester'
# Offline from here: the app starts signed out with no network, and the update server is
# on 127.0.0.1 inside the container.
docker network disconnect bridge "$name" || {
    set_stage run
    exit 1
}
if ! docker exec -u tester -w /home/tester -e OUT=/rig/out -e RIG_OFFLINE=1 \
    -e RIG_TESTS="$tests" "$name" bash /rig/scripts/run.sh; then
    record_fail run
fi
if [[ " $tests " == *" package "* ]]; then
    if ! in_box bash /rig/scripts/package.sh remove "/rig/release/$pkg"; then
        echo "container.sh: $image: removing $pkg left something behind (pkg-results.txt)" >&2
        record_fail remove
    fi
fi
# run.sh starts results.txt afresh: the system header goes first and the package's lines after its own.
prepend_header 1
set_stage "$fail_stage"
exit "$status"
