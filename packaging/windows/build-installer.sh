#!/usr/bin/env bash
# Builds featherplay's per-user installer: the release exe, then
# target/installer/featherplay-setup-<version>.exe (packaging/windows/featherplay.iss), or
# featherplay-setup-<version>-arm64.exe with --arch arm64.
#
# Usage: packaging/windows/build-installer.sh [--arch x64|arm64] [--skip-build] [extra ISCC arguments...]
#   --arch        the exe's architecture, x64 by default. arm64 packages
#                 target/aarch64-pc-windows-msvc/release/featherplay.exe, where
#                 `cargo build --target aarch64-pc-windows-msvc` puts it (release.yml puts
#                 the exe it built on an ARM64 runner there too)
#   --skip-build  package the matching player and cleanup binaries already there
#   extra arguments go to ISCC as they are (no MSYS path conversion), e.g.
#   /O<dir> for another output folder
#
# Needs:
# - Inno Setup 6.7.4: ISCC=<path to ISCC.exe>, or ISCC on PATH, or a standard install.
# - dumpbin.exe from the MSVC build tools, also for --skip-build.
# - cargo. CARGO_CMD=<command> runs the build through something else, such as a wrapper
#   that waits for a build lock (an exported `cargo` shell function is used as well).
#   Building the arm64 exe on an x64 PC also needs the ARM64 MSVC build tools and
#   `rustup target add aarch64-pc-windows-msvc`.
# - The build keys LASTFM_API_KEY, LASTFM_API_SECRET and DISCORD_CLIENT_ID, compiled in with
#   option_env!: in the environment, or in a KEY=value file named by FEATHERPLAY_ENV. The
#   script refuses to build without them (ALLOW_NO_KEYS=1 builds a keyless exe anyway). It
#   never prints them.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

die() {
    echo "build-installer: $*" >&2
    exit 1
}

arch=x64
skip_build=
while [ $# -gt 0 ]; do
    case $1 in
    --arch)
        [ $# -ge 2 ] || die "--arch needs x64 or arm64"
        arch=$2
        shift 2
        ;;
    --skip-build)
        skip_build=1
        shift
        ;;
    *) break ;;
    esac
done

case $arch in
x64)
    target_args=()
    exe=target/release/featherplay.exe
    setup_suffix=
    ;;
arm64)
    target_args=(--target aarch64-pc-windows-msvc)
    exe=target/aarch64-pc-windows-msvc/release/featherplay.exe
    setup_suffix=-arm64
    ;;
*) die "--arch: '$arch' isn't x64 or arm64" ;;
esac

iscc=${ISCC:-}
if [ -z "$iscc" ]; then
    for c in "$(command -v iscc 2>/dev/null || true)" \
        "${LOCALAPPDATA:-}/Programs/Inno Setup 6/ISCC.exe" \
        "${PROGRAMFILES:-C:/Program Files}/Inno Setup 6/ISCC.exe" \
        "C:/Program Files (x86)/Inno Setup 6/ISCC.exe"; do
        if [ -n "$c" ] && [ -f "$c" ]; then
            iscc=$c
            break
        fi
    done
fi
[ -n "$iscc" ] && [ -f "$iscc" ] || die "Inno Setup's ISCC.exe not found; set ISCC=<path>"

# The version the exe reports (Cargo's workspace version, inherited by apps/featherplay).
pkgid=$(cargo pkgid -p featherplay)
version=${pkgid##*[@#]}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
    die "version '$version' isn't x.y.z, which Windows' file version needs"

if [ -z "$skip_build" ]; then
    if [ -n "${FEATHERPLAY_ENV:-}" ]; then
        [ -f "$FEATHERPLAY_ENV" ] || die "FEATHERPLAY_ENV: no file $FEATHERPLAY_ENV"
        set -a
        # shellcheck disable=SC1090
        source "$FEATHERPLAY_ENV"
        set +a
    fi
    for name in LASTFM_API_KEY LASTFM_API_SECRET DISCORD_CLIENT_ID; do
        if [ -z "${!name:-}" ] && [ -z "${ALLOW_NO_KEYS:-}" ]; then
            die "$name is not set (see the header of this script)"
        fi
    done
    ${CARGO_CMD:-cargo} build --release --locked -p featherplay -p featherplay-store "${target_args[@]}"
fi

[ -f "$exe" ] || die "no $exe; build it first, or drop --skip-build"
cleanup=$(dirname "$exe")/featherplay-cleanup.exe
[ -f "$cleanup" ] || die "no $cleanup; build featherplay-store too"

# Same PE32+ checks as apps/featherplay/src/main.rs, also for --skip-build.
u16() { od -An -tu2 -j"$2" -N2 "$1"; }
u32() { od -An -tu4 -j"$2" -N4 "$1"; }
check_payload() {
    local pe optional machine config section count base size flags i
    pe=$(u32 "$1" 60)
    optional=$((pe + 24))
    machine=0x8664
    if [ "$arch" = arm64 ]; then machine=0xaa64; fi
    (( $(u32 "$1" "$pe") == 0x4550 && $(u16 "$1" "$((pe + 4))") == machine &&
        $(u16 "$1" "$optional") == 0x20b )) || die "$1 is not an $arch executable"

    # Map the load configuration's virtual address to its section on disk.
    config=$(u32 "$1" "$((optional + 112 + 10 * 8))")
    section=$((optional + $(u16 "$1" "$((pe + 20))")))
    count=$(u16 "$1" "$((pe + 6))")
    for ((i = 0; i < count; i++, section += 40)); do
        base=$(u32 "$1" "$((section + 12))")
        size=$(u32 "$1" "$((section + 16))")
        if ((config >= base && config + 80 <= base + size)); then
            flags=$((config - base + $(u32 "$1" "$((section + 20))") + 78))
            (( $(u16 "$1" "$flags") == 0x800 )) || die "$1 must load dependencies from System32 only"
            return
        fi
    done
    die "$1 has no load configuration"
}
check_payload "$exe"
check_payload "$cleanup"
grep -aoE -- '--close-installed=[0-9]+[.][0-9]+[.][0-9]+' "$cleanup" |
    grep -Fx -- "--close-installed=$version" >/dev/null || die "$cleanup is not version $version"

# build.rs renders the icon and the wizard images into its OUT_DIR: build/featherplay-<hash>/out
# until Cargo 1.99, build/featherplay/<hash>/out since 1.100. They don't depend on the
# architecture, so an x64 build's serve the arm64 setup too. Old build dirs can linger, so
# take the newest.
icon=$(ls -t target/release/build/featherplay-*/out/featherplay.ico \
    target/release/build/featherplay/*/out/featherplay.ico \
    target/aarch64-pc-windows-msvc/release/build/featherplay-*/out/featherplay.ico \
    target/aarch64-pc-windows-msvc/release/build/featherplay/*/out/featherplay.ico 2>/dev/null |
    head -1 || true)
[ -n "$icon" ] || die "no featherplay.ico under target/release/build; build the release exe"
art=$(dirname "$icon")
for f in installer-small installer-panel installer-small-light installer-panel-light; do
    [ -f "$art/$f.png" ] || die "no $art/$f.png; rebuild the release exe"
done

# The player names the old runtime DLLs so it can retire them after an update.
# Inspect real imports (including delay loads), not arbitrary strings in the image.
dumpbin=$(command -v dumpbin.exe || true)
if [ -z "$dumpbin" ]; then
    vswhere="C:/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
    [ -f "$vswhere" ] || die 'MSVC dumpbin.exe not found on PATH and vswhere.exe is missing'
    dumpbin=$("$vswhere" -all -products '*' -utf8 -find 'VC/Tools/MSVC/**/bin/Host*/*/dumpbin.exe' |
        tr -d '\r' | tr '\\' '/' | grep -Ei '/Host(x64/x64|arm64/arm64|x86/x86)/dumpbin\.exe$' |
        sort -V | tail -1 || true)
    [ -f "$dumpbin" ] || die 'MSVC dumpbin.exe not found'
fi
for file in "$exe" "$cleanup"; do
    imports=$(MSYS_NO_PATHCONV=1 "$dumpbin" /nologo /dependents "$file" | tr -d '\r') ||
        die "could not read imports from $file"
    grep -qiE '^[[:space:]]+kernel32\.dll$' <<<"$imports" || die "could not verify imports in $file"
    runtime=$(grep -iE '^[[:space:]]+(msvcp|vcruntime|concrt|vccorlib|ucrtbase|api-ms-win-crt-)[0-9a-z_-]*\.dll$' <<<"$imports" || true)
    [ -z "$runtime" ] || die "$file needs the Visual C++ runtime ($runtime); build it without RUSTFLAGS"
done

# What Windows shows of the exe, and its manifest (apps/featherplay/build.rs).
win() { cygpath -w "$1"; }
details=$(powershell.exe -NoProfile -Command "\$v = (Get-Item -LiteralPath '$(win "$root/$exe")').VersionInfo
    \$v.CompanyName, \$v.FileDescription, \$v.LegalCopyright, \$v.OriginalFilename, \$v.ProductName, \$v.ProductVersion -join '|'" | tr -d '\r')
expected="candygoogy|featherplay|Copyright (c) candygoogy. MIT licence.|featherplay.exe|featherplay|$version"
[ "$details" = "$expected" ] || die "$exe says '$details' of itself, not '$expected'"
grep -aq 'level="asInvoker"' "$exe" || die "$exe has no complete manifest"

mkdir -p target/installer
# ISCC's switches start with "/", which MSYS would otherwise rewrite as paths.
MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "$iscc" /Qp \
    "/DAppVersion=$version" \
    "/DArch=$arch" \
    "/DExeFile=$(win "$root/$exe")" \
    "/DCleanupFile=$(win "$root/$cleanup")" \
    "/DArtDir=$(win "$root/$art")" \
    "/O$(win "$root/target/installer")" \
    "$@" \
    "$(win "$root/packaging/windows/featherplay.iss")"

# featherplay.iss asks for a 64-bit program to start the x64 setup with: the PE header's machine.
setup=target/installer/featherplay-setup-$version$setup_suffix.exe
if [ "$arch" = x64 ] && [ -f "$setup" ]; then
    pe=$(od -An -tu4 -j60 -N4 "$setup")
    machine=$(od -An -tx2 -j$((pe + 4)) -N2 "$setup" | tr -d ' ')
    [ "$machine" = 8664 ] || die "$setup starts with a program for machine $machine, not 8664"
fi

echo "featherplay.exe ($arch): $(stat -c %s "$exe") bytes"
ls -l "$setup" 2>/dev/null || true
