#!/usr/bin/env bash
# The release AppImage's first start on a bare system, as the AppImage catalog
# (appimage.github.io) tests an AppImage: in a container of <image> with only the libraries
# the AppImage excludelist expects every system to have, and the keyboard data (packages.sh
# bare), no network, no D-Bus and no keyring, as a plain user with a fresh home. It passes
# when a window shows on this machine's X server (Xvfb, started here unless DISPLAY is set)
# within 30 s, as `xdotool search --onlyvisible --name .` finds it, and the program is still
# running. The container shares only the X socket with this machine.
#
# In <out>: results.txt (PASS, FAIL or a setup verdict), bare.stdout and bare.stderr, bare.log (the
# app's log), bare-libs.txt (the libraries the running program has mapped, and from where),
# bare-windows.txt, packages-bare.txt.
#
# Usage: bare.sh <image> <AppImage> <out dir>
#   Needs docker, Xvfb, xdotool, pgrep, and sudo (to read the program's maps).
#   RIG_INSTALL_HOST_TOOLS=1 installs Xvfb and xdotool on the CI runner.
#   Setup outages warn and write verdict.txt. RIG_FAIL_ON_UPSTREAM=1 also fails the run.
set -uo pipefail

image=${1:?usage: bare.sh <image> <AppImage> <out dir>}
appimage=${2:?AppImage}
mkdir -p "${3:?out dir}"
out=$(cd "$3" && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=upstream.sh
. "$scripts/upstream.sh" || exit 1
name=fp-rig-bare-$$
results=$out/results.txt
: >"$results"
rm -f "$out/verdict.txt"
chmod 777 "$out"

result() { echo "$1 bare: $2" | tee -a "$results"; }

untested() {
    setup_verdict "$1" "Bare $image" "$2" || exit 1
    cat >"$out/verdict.txt" <<EOF
verdict=$verdict
system=Bare $image
arch=$(uname -m)
image=$image
stage=$2
upgrade=none
reason=$reason
EOF
    result "$verdict" "$reason"
    warn_upstream
    exit $?
}

if [ "${RIG_INSTALL_HOST_TOOLS:-0}" = 1 ]; then
    if ! { sudo apt-get update && sudo apt-get install -y --no-install-recommends xvfb xdotool; } \
            2>&1 | tee "$out/host-tools.log"; then
        if is_mirror_error "$out/host-tools.log"; then untested 2 host-tools; fi
        untested 4 host-tools
    fi
fi

if [ "${RIG_NO_PULL:-0}" != 1 ]; then
    docker pull -q "$image" >/dev/null || untested 2 pull
fi

xvfb=
if [ -z "${DISPLAY:-}" ]; then
    Xvfb :99 -screen 0 1280x800x24 -nolisten tcp -noreset >"$out/xvfb.log" 2>&1 &
    xvfb=$!
    export DISPLAY=:99
    for _ in $(seq 100); do [ -S /tmp/.X11-unix/X99 ] && break; sleep 0.1; done
fi
cleanup() {
    # The test user's uid inside the container may differ from the host's, and files
    # written by the run can be owner-only: make everything in /out readable before exit.
    docker exec "$name" chmod -R a+rX /out >/dev/null 2>&1 || true
    docker rm -f "$name" >/dev/null 2>&1
    [ -n "$xvfb" ] && kill "$xvfb"
}
trap cleanup EXIT

docker run -d --name "$name" -v "$out:/out" -v "$scripts:/scripts:ro" \
    -v /tmp/.X11-unix:/tmp/.X11-unix -e OUT=/out "$image" sleep infinity >/dev/null || untested 3 container
docker cp "$appimage" "$name:/opt/app.AppImage" >/dev/null
in_box() { docker exec "$name" "$@"; }
in_box chmod 755 /opt/app.AppImage
if ! in_box bash /scripts/packages.sh bare; then
    if is_mirror_error "$out/packages-bare.log"; then untested 2 bare; fi
    result FAIL "the bare packages didn't install"
    exit 1
fi
in_box useradd -m tester
docker network disconnect bridge "$name"

# The first start. FUSE isn't in the container: the runtime extracts the AppImage instead.
docker exec -d -u tester -w /home/tester -e HOME=/home/tester -e DISPLAY="$DISPLAY" "$name" \
    sh -c '/opt/app.AppImage --appimage-extract-and-run >/out/bare.stdout 2>/out/bare.stderr
           echo $? >/out/bare.exit'
window=
for s in $(seq 30); do
    sleep 1
    [ -f "$out/bare.exit" ] && break
    if timeout 5 xdotool search --onlyvisible --name . >/dev/null 2>&1; then
        window=$s
        break
    fi
done
timeout 5 xdotool search --onlyvisible --name . getwindowname %@ >"$out/bare-windows.txt" 2>&1
pid=$(pgrep -f '/appimage_extracted_[0-9a-f]*/AppRun' | head -1)
if [ -n "$pid" ]; then
    sudo cat "/proc/$pid/maps" | awk '$6 ~ /\.so/ { print $6 }' | sort -u >"$out/bare-libs.txt"
    sudo kill -TERM "$pid"
    for _ in $(seq 100); do [ -f "$out/bare.exit" ] && break; sleep 0.1; done
fi
# The run's log, named by its start time (the home has only this run's).
log=$(in_box find /home/tester -name 'featherplay-*.log' 2>/dev/null | LC_ALL=C sort | tail -1)
if [ -n "$log" ]; then
    docker cp "$name:$log" "$out/bare.log" >/dev/null
    chmod a+r "$out/bare.log" 2>/dev/null || true
fi
docker exec "$name" chmod -R a+rX /out >/dev/null 2>&1 || true

code=$(cat "$out/bare.exit" 2>/dev/null || echo "none within 10 s")
if [ -n "$window" ] && [ -n "$pid" ]; then
    result PASS "a window within $window s ($(head -1 "$out/bare-windows.txt")), offline, no D-Bus; SIGTERM: exit $code"
elif [ -n "$window" ]; then
    result FAIL "a window, but the program exited right after (exit $code; bare.stderr)"
elif [ -z "$pid" ]; then
    result FAIL "exited with $code instead of showing a window (bare.stderr)"
else
    result FAIL "no window within 30 s (bare.stderr, bare.log)"
fi
grep -q '^PASS' "$results"
