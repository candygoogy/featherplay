#!/usr/bin/env bash
# Builds the Debian and Fedora packages from the files build-linux.sh staged, for this
# machine's architecture (`uname -m`):
#   target/linux/featherplay_<version>_<amd64|arm64>.deb      Debian, Ubuntu and their kin
#   target/linux/featherplay-<version>.<x86_64|aarch64>.rpm   Fedora, openSUSE and their kin
# build-pisi.sh makes the x86_64 Pisi Linux package separately, from the archive.
# Both packages here install the staged files in the system's folders:
#   /usr/bin/featherplay, the binary as it is (no RUNPATH, no libraries of its own)
#   /usr/share/applications/, metainfo/, icons/hicolor/  the desktop entry (with its
#       featherplay:// handler), the AppStream metadata and the icons
#   /usr/share/doc/featherplay/  LICENSE and THIRD_PARTY.md (the .deb's LICENSE is named
#       `copyright`, where Debian looks for it); the .rpm marks both as licence files, which
#       dnf installs even with `tsflags=nodocs` (Fedora's container images set it)
#   /usr/share/featherplay/package  "deb" or "rpm": how the updater knows a package's copy
#       (crates/controller/src/updates/install.rs, `package`). The desktop installer handles
#       the downloaded update.
# No maintainer scripts: the desktop database, the icon cache and the AppStream catalogue
# are refreshed by the triggers desktop-file-utils, hicolor-icon-theme and AppStream install
# (dpkg triggers on Debian and Ubuntu, rpm file triggers on Fedora). Removing a package
# leaves only the user's own folders (docs/privacy.md).
#
# Dependencies: the libraries the binary links (read from it: an unknown one fails the
# build), those it loads for its window (dlopen: X11 and Wayland, as libs.sh checks), and a
# font; the Noto fonts (other scripts and emoji), the CA certificates and xdg-utils
# (opening links) are recommended. The names are docs/linux.md's table.
#
# Usage: packaging/linux/build-packages.sh <binary> <share dir> <version>
#   <binary>     the release binary (target/release/featherplay)
#   <share dir>  build-linux.sh's target/linux/stage/share
#   <version>    x.y.z
# Needs: dpkg-deb, rpmbuild (Ubuntu's `rpm` package), readelf. No root: dpkg-deb and rpmbuild
# record every file as root's themselves.
# The packages go in CARGO_TARGET_DIR's linux/ (target/linux/ by default), as build-linux.sh's
# other files.
# SOURCE_DATE_EPOCH: every file's time and the packages' build time (default: the last
#   commit's), so the same commit gives the same packages.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

die() {
    echo "build-packages: $*" >&2
    exit 1
}

usage="usage: build-packages.sh <binary> <share dir> <version>"
bin=${1:?$usage}
share=${2:?$usage}
version=${3:?$usage}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version '$version' isn't x.y.z"
[ -f "$bin" ] || die "no binary at $bin"
[ -d "$share/applications" ] || die "no staged files at $share"
for tool in dpkg-deb rpmbuild readelf; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
done

app_id=dev.candygoogy.featherplay
arch=$(uname -m)
case $arch in
x86_64) deb_arch=amd64 ;;
aarch64) deb_arch=arm64 ;;
*) die "no packages for $arch" ;;
esac
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}
maintainer="candygoogy <186837547+candygoogy@users.noreply.github.com>"
homepage=https://featherplay.candygoogy.dev/
summary="A light native player for YouTube Music"

# ----- Dependencies ----------------------------------------------------------------------

# The newest glibc symbol version the binary uses.
glibc=$(readelf -W --dyn-syms "$bin" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
[ -n "$glibc" ] || die "no glibc version in $bin"
deb_depends=("libc6 (>= $glibc)")
rpm_requires=("glibc >= $glibc")
# What the binary links: each soname to its package on Debian and Ubuntu. The .rpm names the
# library itself, since Fedora and openSUSE call the packages differently.
for so in $(readelf -d "$bin" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'); do
    case $so in
    libc.so.6 | libm.so.6 | libpthread.so.0 | libdl.so.2 | librt.so.1 | ld-linux-*) continue ;;
    # Rune loads display and font libraries at runtime. The package lists below
    # also cover direct links from the platform crate.
    libxkbcommon.so.0 | libxkbcommon-x11.so.0 | libxcb.so.1 | libwayland-client.so.0 | \
        libX11.so.6 | libfontconfig.so.1 | libfreetype.so.6) continue ;;
    libgcc_s.so.1) deb=libgcc-s1 ;;
    libstdc++.so.6) deb=libstdc++6 ;;
    # Ubuntu 24.04 and Debian 13 renamed it for the 64-bit time_t move.
    libasound.so.2) deb="libasound2t64 | libasound2" ;;
    libdbus-1.so.3) deb=libdbus-1-3 ;;
    *) die "the binary links $so, which has no package here: add it to this list" ;;
    esac
    deb_depends+=("$deb")
    rpm_requires+=("$so()(64bit)")
done
# What it loads for its window (libs.sh's run-time list), and the font for the
# interface's symbols when nothing else has them.
deb_depends+=(libx11-6 libx11-xcb1 libxcursor1 libxi6 libxcb1 libxkbcommon0 libxkbcommon-x11-0
    libwayland-client0 libfontconfig1 libfreetype6 fonts-dejavu-core hicolor-icon-theme)
for so in libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libxcb.so.1 libxkbcommon.so.0 \
    libxkbcommon-x11.so.0 libwayland-client.so.0 libfontconfig.so.1 libfreetype.so.6; do
    rpm_requires+=("$so()(64bit)")
done
rpm_requires+=("(dejavu-sans-fonts or dejavu-fonts)" hicolor-icon-theme)
deb_recommends=(fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji ca-certificates xdg-utils)
rpm_recommends=(google-noto-sans-cjk-fonts
    "(google-noto-color-emoji-fonts or google-noto-coloremoji-fonts)"
    google-noto-sans-math-fonts google-noto-sans-symbols-fonts google-noto-sans-arabic-fonts
    google-noto-sans-hebrew-fonts google-noto-sans-thai-fonts
    google-noto-sans-devanagari-fonts google-noto-sans-armenian-fonts ca-certificates xdg-utils)
join() {
    local IFS=,
    local s="$*"
    echo "${s//,/, }"
}

# ----- The tree both packages hold --------------------------------------------------------

out=${CARGO_TARGET_DIR:-target}/linux
mkdir -p "$out"
out=$(cd "$out" && pwd)
tree=$out/pkg/root
rm -rf "$out/pkg"
mkdir -p "$tree/usr/bin" "$tree/usr/share/featherplay" "$tree/usr/share/doc/featherplay"
install -m 755 "$bin" "$tree/usr/bin/featherplay"
cp -r "$share/applications" "$share/metainfo" "$share/icons" "$tree/usr/share/"
install -m 644 THIRD_PARTY.md "$tree/usr/share/doc/featherplay/"
find "$tree" -type d -exec chmod 755 {} +
find "$tree/usr/share" -type f -exec chmod 644 {} +

# stamp <format>: the package marker, then every file's time.
stamp() {
    echo "$1" >"$tree/usr/share/featherplay/package"
    chmod 644 "$tree/usr/share/featherplay/package"
    find "$tree" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
}

# ----- .deb --------------------------------------------------------------------------------

deb=$out/featherplay_${version}_$deb_arch.deb
rm -f "$deb"
install -m 644 LICENSE "$tree/usr/share/doc/featherplay/copyright"
stamp deb
mkdir -p "$tree/DEBIAN"
(cd "$tree" && find usr -type f | LC_ALL=C sort | xargs md5sum) >"$tree/DEBIAN/md5sums"
size_kb=$(du -sk --exclude=DEBIAN "$tree" | cut -f1)
cat >"$tree/DEBIAN/control" <<EOF
Package: featherplay
Version: $version
Architecture: $deb_arch
Maintainer: $maintainer
Installed-Size: $size_kb
Depends: $(join "${deb_depends[@]}")
Recommends: $(join "${deb_recommends[@]}")
Section: sound
Priority: optional
Homepage: $homepage
Description: $summary
 featherplay plays your YouTube Music library, playlists, search results and
 radio from one native program written in Rust, with no web browser behind
 its window. It keeps Last.fm and ListenBrainz scrobbling, media keys,
 SponsorBlock, Discord status and synced lyrics.
 .
 It is an independent project, not made, endorsed or supported by Google or
 YouTube. The Linux version is experimental.
EOF
chmod 644 "$tree/DEBIAN/control" "$tree/DEBIAN/md5sums"
chmod 755 "$tree/DEBIAN"
touch -d "@$SOURCE_DATE_EPOCH" "$tree/DEBIAN" "$tree/DEBIAN"/*
dpkg-deb --root-owner-group -Zxz --build "$tree" "$deb" >/dev/null
rm -rf "$tree/DEBIAN" "$tree/usr/share/doc/featherplay/copyright"

# ----- .rpm --------------------------------------------------------------------------------

rpm_file=$out/featherplay-$version.$arch.rpm
rm -f "$rpm_file"
install -m 644 LICENSE "$tree/usr/share/doc/featherplay/LICENSE"
stamp rpm
top=$out/pkg/rpmbuild
mkdir -p "$top/SPECS" "$top/BUILD" "$top/rpmdb"
spec=$top/SPECS/featherplay.spec
{
    cat <<EOF
Name: featherplay
Version: $version
Release: 1
Summary: $summary
License: MIT
URL: $homepage
Packager: $maintainer
# The binary is built and stripped already: no debug package, no build-id links, nothing
# rewritten, and only the dependencies named here.
AutoReqProv: no
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}
EOF
    for r in "${rpm_requires[@]}"; do echo "Requires: $r"; done
    for r in "${rpm_recommends[@]}"; do echo "Recommends: $r"; done
    cat <<EOF

%description
featherplay plays your YouTube Music library, playlists, search results and radio from one
native program written in Rust, with no web browser behind its window. It keeps Last.fm and
ListenBrainz scrobbling, media keys, SponsorBlock, Discord status and synced lyrics.

It is an independent project, not made, endorsed or supported by Google or YouTube. The
Linux version is experimental.

%install
cp -a "$tree/." %{buildroot}/

%files
/usr/bin/featherplay
/usr/share/applications/$app_id.desktop
/usr/share/metainfo/$app_id.metainfo.xml
/usr/share/icons/hicolor/*/apps/$app_id.*
%dir /usr/share/featherplay
/usr/share/featherplay/package
%dir /usr/share/doc/featherplay
%license /usr/share/doc/featherplay/THIRD_PARTY.md
%license /usr/share/doc/featherplay/LICENSE
EOF
} >"$spec"
# Its own empty package database (Ubuntu has none to read), the payload in xz, which every rpm reads; the build time and every file's time from
# SOURCE_DATE_EPOCH (the first macro for rpm 4.14-4.19, the second since 4.20).
rpmbuild -bb --quiet --target "$arch" \
    --define "_topdir $top" \
    --define "_dbpath $top/rpmdb" \
    --define "_rpmdir $top/RPMS" \
    --define "_build_name_fmt %%{NAME}-%%{VERSION}.%%{ARCH}.rpm" \
    --define "_binary_payload w6.xzdio" \
    --define "_buildhost featherplay" \
    --define "use_source_date_epoch_as_buildtime 1" \
    --define "clamp_mtime_to_source_date_epoch 1" \
    --define "build_mtime_policy clamp_to_source_date_epoch" \
    "$spec"
mv "$top/RPMS/featherplay-$version.$arch.rpm" "$rpm_file"
rm -rf "$out/pkg"

ls -l "$deb" "$rpm_file"
