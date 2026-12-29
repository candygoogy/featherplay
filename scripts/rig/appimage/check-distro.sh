#!/usr/bin/env bash
# Runs the distribution container test on today's updated system (container.sh with
# RIG_UPGRADE=1), and when it fails, tells an upstream change or mirror outage apart from
# a fault in featherplay by retrying the exact same files on the untouched baseline image
# (RIG_UPGRADE=0, using RIG_BASELINE_IMAGE when set or the same base image otherwise).
#
# Writes a structured verdict to <rig>/out/verdict.txt:
#   PASS              passed on today's updated system
#   OUR_FAULT         failed on both today's updated system and the untouched baseline image
#   UPSTREAM_CHANGED  failed on today's updated system, passed on the untouched baseline image
#   UPSTREAM_SYSTEM   the distribution's own upgrade failed before featherplay ran
#   UPSTREAM_MIRROR   registry or package mirror unreachable
#
# Exit code:
#   0  PASS, or UPSTREAM_* (emits ::warning:: so PRs and releases are not blocked)
#   1  OUR_FAULT (emits ::error:: and blocks), or UPSTREAM_* when RIG_FAIL_ON_UPSTREAM=1
#
# Usage: check-distro.sh <image> <rig dir>
set -uo pipefail

image=${1:?usage: check-distro.sh <image> <rig dir>}
rig=$(cd "${2:?rig dir}" && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
baseline_image=${RIG_BASELINE_IMAGE:-$image}
fail_on_upstream=${RIG_FAIL_ON_UPSTREAM:-0}

read_kv() {
    local file=$1 key=$2 default=${3:-unknown}
    [ -f "$file" ] || { echo "$default"; return; }
    local val
    val=$(awk -F= -v k="$key" '$1 == k { sub(/^[^=]*=/, ""); print; exit }' "$file")
    echo "${val:-$default}"
}

RIG_UPGRADE=1 "$scripts/container.sh" "$image" "$rig"
rc=$?

sys=$rig/out/system.txt
os_pretty=$(read_kv "$sys" os_pretty "$image")
digest=$(read_kv "$sys" digest unknown)
image_date=$(read_kv "$sys" image_date unknown)
arch=$(read_kv "$sys" arch "$(uname -m)")
stage=$(cat "$rig/out/stage.txt" 2>/dev/null || echo unknown)
upgrade_summary=$(cat "$rig/out/upgrade-summary.txt" 2>/dev/null || echo "not recorded")

verdict=PASS
reason="passed on today's updated $os_pretty"
exit_code=0

if [ "$rc" = 0 ]; then
    verdict=PASS
elif [ "$rc" = 2 ]; then
    verdict=UPSTREAM_MIRROR
    reason="$os_pretty mirror or registry unreachable (stage: $stage); not a fault in featherplay"
    echo "::warning::$reason"
    [ "$fail_on_upstream" = 1 ] && exit_code=1
elif [ "$rc" = 3 ]; then
    verdict=UPSTREAM_SYSTEM
    reason="$os_pretty system upgrade failed before featherplay ran (stage: $stage); not a fault in featherplay"
    echo "::warning::$reason"
    [ "$fail_on_upstream" = 1 ] && exit_code=1
else
    # Failed on a featherplay step (packages, libs, install, run or remove).
    # Compare against the untouched baseline image using the exact same artifacts.
    echo "check-distro.sh: $os_pretty failed at stage '$stage'; retrying on untouched baseline ($baseline_image) to tell upstream change apart from our fault"
    base_rig=$(mktemp -d)
    # The test user reads it through the mount; its uid inside isn't ours outside.
    chmod 755 "$base_rig"
    trap 'rm -rf "$base_rig"' EXIT
    for item in release test scripts server keys fixtures tone-10s.m4a; do
        [ -e "$rig/$item" ] && cp -a "$rig/$item" "$base_rig/"
    done
    RIG_UPGRADE=0 "$scripts/container.sh" "$baseline_image" "$base_rig"
    base_rc=$?
    rm -rf "$rig/out/baseline"
    mkdir -p "$rig/out/baseline"
    cp -r "$base_rig/out/." "$rig/out/baseline/" 2>/dev/null || true
    chmod -R a+rX "$rig/out/baseline" 2>/dev/null || true
    base_stage=$(cat "$base_rig/out/stage.txt" 2>/dev/null || echo unknown)
    base_digest=$(read_kv "$base_rig/out/system.txt" digest unknown)

    if [ "$base_rc" = 0 ]; then
        verdict=UPSTREAM_CHANGED
        reason="$os_pretty changed: failed on today's updated system (stage: $stage), passed on the untouched baseline image ($baseline_image)"
        echo "::warning::$reason"
        [ "$fail_on_upstream" = 1 ] && exit_code=1
    elif [ "$base_rc" = 2 ]; then
        verdict=UPSTREAM_MIRROR
        reason="$os_pretty mirror unreachable while checking baseline image ($baseline_image); cannot blame featherplay"
        echo "::warning::$reason"
        [ "$fail_on_upstream" = 1 ] && exit_code=1
    else
        verdict=OUR_FAULT
        reason="our package or AppImage is broken on $os_pretty: failed on both today's updated system (stage: $stage) and the untouched baseline image (stage: $base_stage)"
        echo "::error::$reason"
        exit_code=1
    fi
fi

cat >"$rig/out/verdict.txt" <<EOF
verdict=$verdict
system=$os_pretty
arch=$arch
image=$image
digest=$digest
image_date=$image_date
baseline_image=$baseline_image
baseline_digest=${base_digest:-}
stage=$stage
upgrade=$upgrade_summary
reason=$reason
EOF

{
    echo
    echo "VERDICT $verdict: $reason"
} >>"$rig/out/results.txt"

cat "$rig/out/verdict.txt"
exit "$exit_code"
