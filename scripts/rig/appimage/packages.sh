#!/usr/bin/env bash
# Manages packages as root inside a distribution's container, and writes what it did into
# $OUT/upgrade.txt or $OUT/packages-<set>.txt:
#   upgrade  bring the container fully up to date (apt-get full-upgrade, dnf upgrade,
#            pacman -Syu, zypper update/dist-upgrade, or pisi ur + pisi up -dvys
#            --ignore-safety), and record the package version diff (before -> after) in
#            $OUT/upgrade.txt and $OUT/upgrade-summary.txt.
#   runtime  what featherplay's AppImage needs and a desktop install already has: the
#            libraries the binary links (fontconfig, FreeType, ALSA; no OpenSSL, its TLS is
#            built in) and those it loads at run time for an X11 or Wayland window (libX11,
#            libX11-xcb, libXcursor, libXi, libxcb, libxkbcommon, libxkbcommon-x11,
#            libwayland-client), and one font.
#            libs.sh then checks that these are enough, before anything else is installed.
#   rig      what the rig itself needs: an X server (Xvfb), and for the tests python3 (the
#            update server), procps (pgrep), findutils and useradd.
#   sound    a sound server for the null sink, as a desktop has one: PulseAudio, pactl, and
#            ALSA's pulse plugin (the route ALSA programs such as featherplay take to it).
#   bare     for bare.sh, Ubuntu and Debian only: of the libraries the binary loads, only
#            those the AppImage excludelist expects every system to have (fontconfig,
#            FreeType, ALSA, libX11, libX11-xcb, libxcb, libwayland-client), and the
#            keyboard data (xkb-data), which every system with a display server has
#            (xkbcommon can't start without it); the AppImage brings the rest.
# The distribution is /etc/os-release's ID: ubuntu, debian, fedora, arch, opensuse-leap,
# opensuse-tumbleweed or pisilinux.
#
# Usage: packages.sh upgrade|runtime|rig|sound|bare
set -euo pipefail

set_name=${1:?usage: packages.sh upgrade|runtime|rig|sound|bare}
out=${OUT:-/rig/out}
mkdir -p "$out"
# shellcheck disable=SC1091
. /etc/os-release

apt_update() {
    # archive.ubuntu.com can serve a mid-sync Packages index; retry on a clean list dir.
    local stamp=/tmp/.fp-apt-updated
    [ -f "$stamp" ] && return 0
    local attempt delay
    for attempt in 1 2 3 4; do
        if apt-get update -qq -o Acquire::Retries=3; then
            : >"$stamp"
            return 0
        fi
        rm -rf /var/lib/apt/lists/*
        if [ "$attempt" -lt 4 ]; then
            delay=$((attempt * 5))
            echo "packages.sh: apt-get update failed (attempt $attempt/4), retrying in ${delay}s" >&2
            sleep "$delay"
        fi
    done
    return 1
}

zypper_refresh() {
    local stamp=/tmp/.fp-zypper-refreshed
    [ -f "$stamp" ] && return 0
    if zypper --non-interactive --gpg-auto-import-keys refresh; then
        : >"$stamp"
        return 0
    fi
    return 1
}

pkg_versions() {
    case $ID in
    ubuntu | debian)
        dpkg-query -W -f '${Package}\t${Version}\n' | LC_ALL=C sort
        ;;
    fedora | opensuse-leap | opensuse-tumbleweed)
        rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\n' | LC_ALL=C sort
        ;;
    arch)
        pacman -Q | awk '{print $1 "\t" $2}' | LC_ALL=C sort
        ;;
    pisilinux)
        # pisi li -Ni prints "name | summary | version-release" columns.
        pisi li -Ni | awk -F'|' '
            NF >= 3 {
                name = $1; ver = $3
                gsub(/^[[:space:]]+|[[:space:]]+$/, "", name)
                gsub(/^[[:space:]]+|[[:space:]]+$/, "", ver)
                if (name != "" && name != "Name" && name != "Package Name" && ver != "") print name "\t" ver
            }
        ' | LC_ALL=C sort
        ;;
    esac
}

if [ "$set_name" = upgrade ]; then
    log=$out/upgrade.log
    : >"$log"
    pkg_versions >"$out/upgrade-before.txt"
    echo "packages.sh: upgrading $PRETTY_NAME ($(uname -m))"
    case $ID in
    ubuntu | debian)
        export DEBIAN_FRONTEND=noninteractive
        if ! apt_update >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        if ! apt-get full-upgrade -y -q -o Acquire::Retries=3 \
            -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold \
            >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        ;;
    fedora)
        if ! dnf -y -q upgrade >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        ;;
    arch)
        if ! pacman -Syu --noconfirm --noprogressbar >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        ;;
    opensuse-leap | opensuse-tumbleweed)
        if ! zypper_refresh >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        zyp_cmd=update
        [ "$ID" = opensuse-tumbleweed ] && zyp_cmd=dist-upgrade
        zyp_rc=0
        zypper --non-interactive "$zyp_cmd" --no-recommends >>"$log" 2>&1 || zyp_rc=$?
        if [ "$zyp_rc" = 103 ]; then
            # zypper updated itself and asks to run again to finish the remaining packages.
            zyp_rc=0
            zypper --non-interactive "$zyp_cmd" --no-recommends >>"$log" 2>&1 || zyp_rc=$?
        fi
        # 102 = ZYPPER_EXIT_INF_REBOOT_NEEDED (upgrade succeeded, e.g. glibc updated).
        if [ "$zyp_rc" != 0 ] && [ "$zyp_rc" != 102 ]; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        ;;
    pisilinux)
        # Update the binary repository, then upgrade the chroot to today's packages.
        # -d debug, -v verbose, -y yes-all, -s compare-sha1sum, -b bypass second repo refresh,
        # --ignore-safety skips desktop system.base bootstrapping in the minimal chroot.
        if ! pisi ur beta >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        if ! pisi up -dvys -b --ignore-safety >>"$log" 2>&1; then
            tail -n 30 "$log" >&2
            exit 1
        fi
        ;;
    *)
        echo "packages.sh: cannot upgrade unknown distribution '$ID'" >&2
        exit 1
        ;;
    esac
    : >/tmp/.fp-upgraded
    pkg_versions >"$out/upgrade-after.txt"

    # Re-read os-release in case the upgrade moved a point release (e.g. Debian/Ubuntu/Pisi).
    # shellcheck disable=SC1091
    . /etc/os-release

    # In bash alone: Tumbleweed's image has no awk.
    declare -A before=() after=()
    bcount=0 acount=0 up=0 add=0 rem=0
    while IFS=$'\t' read -r name version; do
        before[$name]=$version
        bcount=$((bcount + 1))
    done <"$out/upgrade-before.txt"
    while IFS=$'\t' read -r name version; do
        after[$name]=$version
        acount=$((acount + 1))
    done <"$out/upgrade-after.txt"
    for name in "${!after[@]}"; do
        if [ -z "${before[$name]+set}" ]; then
            echo "  $name: ${after[$name]}" >>"$out/.upgrade-add"
            add=$((add + 1))
        elif [ "${before[$name]}" != "${after[$name]}" ]; then
            echo "  $name: ${before[$name]} -> ${after[$name]}" >>"$out/.upgrade-up"
            up=$((up + 1))
        fi
    done
    for name in "${!before[@]}"; do
        if [ -z "${after[$name]+set}" ]; then
            echo "  $name: ${before[$name]}" >>"$out/.upgrade-rem"
            rem=$((rem + 1))
        fi
    done
    if [ $((up + add + rem)) = 0 ]; then
        echo "already up to date ($acount packages)"
    else
        echo "$up upgraded, $add added, $rem removed ($bcount -> $acount packages)"
    fi >"$out/upgrade-summary.txt"
    {
        echo "# $PRETTY_NAME ($(uname -m))"
        echo "summary: $(cat "$out/upgrade-summary.txt")"
        if [ -s "$out/.upgrade-up" ]; then
            echo "upgraded:"
            LC_ALL=C sort "$out/.upgrade-up"
        fi
        if [ -s "$out/.upgrade-add" ]; then
            echo "added:"
            LC_ALL=C sort "$out/.upgrade-add"
        fi
        if [ -s "$out/.upgrade-rem" ]; then
            echo "removed:"
            LC_ALL=C sort "$out/.upgrade-rem"
        fi
    } >"$out/upgrade.txt"
    rm -f "$out/.upgrade-up" "$out/.upgrade-add" "$out/.upgrade-rem"
    echo "packages.sh: upgrade done: $(cat "$out/upgrade-summary.txt")"
    exit 0
fi

case "$ID:$set_name" in
ubuntu:runtime | debian:runtime | ubuntu:bare | debian:bare)
    # 24.04 and Debian 13 renamed ALSA's library for the 64-bit time_t move.
    apt_update >"$out/packages-$set_name.log" 2>&1 || { tail -n 30 "$out/packages-$set_name.log" >&2; exit 1; }
    t64=
    if apt-cache show libasound2t64 >/dev/null 2>&1; then t64=t64; fi
    if [ "$set_name" = bare ]; then
        pkgs="libfontconfig1 libfreetype6 libasound2$t64 libx11-6 libx11-xcb1 libxcb1
              libwayland-client0 xkb-data"
    else
        pkgs="libfontconfig1 libfreetype6 libasound2$t64 libx11-6 libx11-xcb1
              libxcursor1 libxi6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0
              fonts-dejavu-core"
    fi
    ;;
ubuntu:rig | debian:rig)
    pkgs="xvfb python3 procps findutils passwd"
    ;;
ubuntu:sound | debian:sound)
    pkgs="pulseaudio pulseaudio-utils libasound2-plugins"
    ;;
fedora:runtime)
    pkgs="fontconfig freetype alsa-lib libX11 libX11-xcb libXcursor libXi libxcb
          libxkbcommon libxkbcommon-x11 libwayland-client dejavu-sans-fonts"
    ;;
fedora:rig)
    pkgs="xorg-x11-server-Xvfb python3 procps-ng findutils shadow-utils"
    ;;
fedora:sound)
    pkgs="pulseaudio pulseaudio-utils alsa-plugins-pulseaudio"
    ;;
arch:runtime)
    # libX11-xcb is part of libx11 here.
    pkgs="fontconfig freetype2 alsa-lib libx11 libxcursor libxi libxcb libxkbcommon
          libxkbcommon-x11 wayland ttf-dejavu"
    ;;
arch:rig)
    pkgs="xorg-server-xvfb python procps-ng findutils shadow"
    ;;
arch:sound)
    pkgs="pulseaudio pulseaudio-alsa alsa-plugins"
    ;;
opensuse-leap:runtime | opensuse-tumbleweed:runtime)
    pkgs="fontconfig libfreetype6 libasound2 libX11-6 libX11-xcb1 libXcursor1 libXi6 libxcb1
          libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 xkeyboard-config dejavu-fonts"
    ;;
opensuse-leap:rig | opensuse-tumbleweed:rig)
    pkgs="xorg-x11-server-Xvfb python3 procps findutils shadow"
    ;;
opensuse-leap:sound | opensuse-tumbleweed:sound)
    # Leap 16.0 removed the pulseaudio daemon (PipeWire only); container.sh skips `play` there
    # when this fails, while Tumbleweed still ships pulseaudio and runs `play`.
    pkgs="pulseaudio pulseaudio-utils alsa-plugins-pulse"
    ;;
*)
    echo "packages.sh: no '$set_name' packages for $ID" >&2
    exit 1
    ;;
esac
# shellcheck disable=SC2086
set -- $pkgs

log=$out/packages-$set_name.log
echo "packages.sh: $PRETTY_NAME, $set_name: $*"
case $ID in
ubuntu | debian)
    export DEBIAN_FRONTEND=noninteractive
    if ! apt_update >>"$log" 2>&1; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    before=$(dpkg-query -W -f '${Package}\n' | sort)
    if ! apt-get install -y -qq --no-install-recommends -o Acquire::Retries=3 "$@" >>"$log" 2>&1; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    after=$(dpkg-query -W -f '${Package}\n' | sort)
    ;;
fedora)
    before=$(rpm -qa --qf '%{NAME}\n' | sort)
    if ! dnf -y -q install --setopt=install_weak_deps=False "$@" >>"$log" 2>&1; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    after=$(rpm -qa --qf '%{NAME}\n' | sort)
    ;;
arch)
    before=$(pacman -Qq | sort)
    if [ -f /tmp/.fp-upgraded ]; then
        pac_op=-S
    else
        pac_op=-Sy
    fi
    if ! pacman "$pac_op" --noconfirm --needed --noprogressbar "$@" >>"$log" 2>&1; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    after=$(pacman -Qq | sort)
    ;;
opensuse-leap | opensuse-tumbleweed)
    if ! zypper_refresh >>"$log" 2>&1; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    before=$(rpm -qa --qf '%{NAME}\n' | sort)
    zyp_rc=0
    zypper --non-interactive install --no-recommends "$@" >>"$log" 2>&1 || zyp_rc=$?
    if [ "$zyp_rc" != 0 ] && [ "$zyp_rc" != 102 ]; then
        tail -n 30 "$log" >&2
        exit 1
    fi
    after=$(rpm -qa --qf '%{NAME}\n' | sort)
    ;;
esac

# What was asked for, then everything that came with it.
{
    echo "# $PRETTY_NAME ($(uname -m)), $set_name set"
    echo "asked: $*"
    echo "installed with them: $(comm -13 <(echo "$before") <(echo "$after") | tr '\n' ' ')"
} | tee "$out/packages-$set_name.txt"
