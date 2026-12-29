#!/usr/bin/env bash
# Shared by the distribution and bare AppImage checks.

is_mirror_error() {
    local file=$1
    [ -f "$file" ] || return 1
    grep -Eiq \
        'Could not resolve|Temporary failure resolving|Name or service not known|Failed to fetch|Connection timed out|Connection refused|Cannot download|Errors during downloading metadata|Cannot prepare internal mirrorlist|Could not connect|Couldn.t connect to server|SSL connect error|HTTP Error 50[0-9]|502 Bad Gateway|503 Service Unavailable|504 Gateway Timeout|URLError|urlopen error|socket\.timeout|TimeoutError|Failed to retrieve|failed retrieving file|unable to retrieve|Transfer closed|Operation too slow|Connection reset by peer|Network is unreachable|No route to host|Could not fetch|Failed to synchronize|Error: Failed to download metadata|Download \(curl\) error|Timeout exceeded when accessing|Valid metadata not found|File .* not found on medium|Error retrieving|Empty destination in URI|Repository .* is invalid' \
        "$file"
}

# Set verdict and reason only for setup failures. Both images use today's repositories.
setup_verdict() {
    local system=$2 stage=$3
    case $1 in
        2) verdict=UPSTREAM_MIRROR; reason="mirror or registry unreachable" ;;
        3) verdict=UPSTREAM_SYSTEM; reason="system setup or upgrade failed" ;;
        4) verdict=UPSTREAM_TOOLS; reason="test tools did not install" ;;
        *) return 1 ;;
    esac
    reason="$system was NOT tested: $reason (stage: $stage)"
}

warn_upstream() {
    echo "::warning::$verdict: $reason"
    [ "${RIG_FAIL_ON_UPSTREAM:-0}" != 1 ]
}
