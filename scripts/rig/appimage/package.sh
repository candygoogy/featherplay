#!/usr/bin/env bash
# Installs or removes featherplay's .deb, .rpm or .pisi, as root inside a distribution's container
# (container.sh), the way a user would: with the system's package manager, its dependencies
# and what it recommends. Writes one PASS/FAIL line per step to $OUT/pkg-results.txt
# (container.sh adds them to results.txt), and the details to $OUT/pkg-*.txt.
#
#   install  first notes every path outside /home, /tmp, /proc, /sys and the rig whose name
#            holds "featherplay" (none in a fresh container); then apt-get, dnf, zypper or
#            pisi installs it (online). Checks: the package is installed, each package it recommends too (a
#            misspelt name is skipped silently by both managers), the files are where they
#            belong, the package marker names the format (the updater reads it:
#            updates/install.rs, `package_at`), and the desktop database, where the system
#            has one, maps featherplay:// to its desktop entry (the triggers ran).
#   remove   dpkg --purge, rpm -e or pisi rm (offline), then the same search: no path may be left
#            that wasn't there before the install (the user's own folders aren't searched).
#
# Usage: package.sh install|remove <package file>
set -uo pipefail

action=${1:?usage: package.sh install|remove <package file>}
file=${2:?usage: package.sh install|remove <package file>}
out=${OUT:-/rig/out}
results=$out/pkg-results.txt
app_id=dev.candygoogy.featherplay
# shellcheck disable=SC1091
. /etc/os-release
failed=0

result() {
    echo "$1 package-$action: $2" | tee -a "$results"
    if [ "$1" = FAIL ]; then failed=1; fi
}

# Every path of featherplay's on the system, the user's own folders and the rig left out.
leftovers() {
    find / -xdev \( -path /proc -o -path /sys -o -path /home -o -path /tmp -o -path /rig \
        -o -path /var/tmp \) -prune -o -name '*featherplay*' -print 2>/dev/null | sort
}

case $ID in
ubuntu | debian) format=deb ;;
fedora | opensuse-leap | opensuse-tumbleweed) format=rpm ;;
pisilinux) format=pisi ;;
*)
    result FAIL "no package for $ID"
    exit 1
    ;;
esac

if [ "$action" = install ]; then
    leftovers >"$out/pkg-before.txt"
    if [ $format = deb ]; then
        export DEBIAN_FRONTEND=noninteractive
        # Recommends on, as apt's default is (a container's may not be).
        apt-get install -y -q -o Acquire::Retries=3 -o APT::Install-Recommends=true "$file" \
            >"$out/pkg-install.txt" 2>&1
        code=$?
        expected=$(dpkg-deb --show --showformat='install ok installed ${Version} ${Architecture}' "$file")
        installed=$(dpkg-query -W -f '${Status} ${Version} ${Architecture}' featherplay 2>/dev/null)
        recommends=$(dpkg-deb -f "$file" Recommends | tr ',' '\n' | sed 's/|.*//; s/(.*//; s/ //g')
        is_installed() { dpkg-query -W -f '${Status}' "$1" 2>/dev/null | grep -q 'install ok installed'; }
    elif [ $format = pisi ]; then
        # The chroot lacks much of system.base. Bootstrapping it would install
        # net-tools over procps's /usr/share/man/pt_BR/man5. Skip only that
        # bootstrap, keeping dependency resolution and file conflict checks.
        pisi install --ignore-safety -y "$file" >"$out/pkg-install.txt" 2>&1
        code=$?
        expected=${file##*/}
        expected=${expected#featherplay-}
        expected=${expected%.x86_64.pisi}
        installed=$(pisi li -Ni | awk -F'|' '/^featherplay +\|/ {gsub(/ /, "", $3); print $3}')
        recommends=
    else
        if [ "$ID" = fedora ]; then
            # Weak dependencies on, as dnf's default is (Fedora's container image turns them off).
            dnf -y install --setopt=install_weak_deps=True "$file" >"$out/pkg-install.txt" 2>&1
            code=$?
        else
            # Weak dependencies on, as zypper's default on desktops is (containers set
            # solver.onlyRequires). Local unsigned .rpm needs --allow-unsigned-rpm.
            zypper --non-interactive install --recommends --allow-unsigned-rpm "$file" >"$out/pkg-install.txt" 2>&1
            code=$?
            [ "$code" = 102 ] && code=0
        fi
        expected=$(rpm -qp "$file" 2>/dev/null)
        installed=$(rpm -q featherplay 2>/dev/null)
        recommends=$(rpm -qp --recommends "$file" 2>/dev/null)
        is_installed() { rpm -q --whatprovides "$1" >/dev/null 2>&1; }
    fi
    if [ "$code" != 0 ] || [ -z "$expected" ] || [ "$installed" != "$expected" ]; then
        result FAIL "the $format didn't install (exit $code; wanted '$expected', got '$installed'; pkg-install.txt)"
        exit 1
    fi
    missing=
    if [ "$format" = rpm ]; then
        while IFS= read -r line; do
            [ -n "$line" ] || continue
            if [[ $line == '('*' or '*')' ]]; then
                ok=0
                for opt in ${line//[()]/}; do
                    [ "$opt" = or ] && continue
                    if is_installed "$opt"; then
                        ok=1
                        break
                    fi
                done
                [ "$ok" = 1 ] || missing="$missing $line"
            else
                opt=${line%% *}
                is_installed "$opt" || missing="$missing $opt"
            fi
        done <<<"$recommends"
    else
        for r in $recommends; do
            is_installed "$r" || missing="$missing $r"
        done
    fi
    [ -z "$missing" ] || result FAIL "recommended but not installed:$missing"
    absent=
    doc=/usr/share/doc/featherplay/THIRD_PARTY.md
    for f in /usr/bin/featherplay /usr/share/applications/$app_id.desktop \
        /usr/share/metainfo/$app_id.metainfo.xml /usr/share/icons/hicolor/256x256/apps/$app_id.png \
        /usr/share/icons/hicolor/scalable/apps/$app_id.svg $doc; do
        # Ubuntu's container images tell dpkg to leave out /usr/share/doc (path-exclude in
        # /etc/dpkg/dpkg.cfg.d/excludes): there the package must list the notices instead.
        if [ "$f" = $doc ] && [ $format = deb ] &&
            grep -qs '^path-exclude=/usr/share/doc' /etc/dpkg/dpkg.cfg.d/*; then
            listing=$(dpkg-deb -c "$file")
            grep -q "\.$doc\$" <<<"$listing" || absent="$absent $f (not in the package)"
            continue
        fi
        [ -e "$f" ] || absent="$absent $f"
    done
    [ -z "$absent" ] || result FAIL "missing after the install:$absent"
    [ -x /usr/bin/featherplay ] || result FAIL "the installed binary isn't executable"
    desktop=/usr/share/applications/$app_id.desktop
    grep -Fxq 'Exec=featherplay %u' "$desktop" || result FAIL "the desktop launcher doesn't forward a URI"
    grep -Fq 'x-scheme-handler/featherplay;' "$desktop" || result FAIL "the desktop entry lacks the URI handler"
    marker=$(cat /usr/share/featherplay/package 2>/dev/null)
    [ "$marker" = $format ] || result FAIL "the package marker says '$marker', not $format"
    handler=skipped
    if command -v update-desktop-database >/dev/null; then
        if grep -q "^x-scheme-handler/featherplay=$app_id.desktop" /usr/share/applications/mimeinfo.cache 2>/dev/null; then
            handler="featherplay:// registered"
        else
            result FAIL "the desktop database has no featherplay:// handler (the trigger didn't run)"
        fi
    fi
    [ $failed = 1 ] || result PASS "$(basename "$file"): $installed; recommends installed; files in place; marker $marker; $handler"
else
    if [ $format = deb ]; then
        dpkg --purge featherplay >"$out/pkg-remove.txt" 2>&1
    elif [ $format = pisi ]; then
        pisi rm -y featherplay >"$out/pkg-remove.txt" 2>&1
    else
        rpm -e featherplay >"$out/pkg-remove.txt" 2>&1
    fi
    code=$?
    leftovers >"$out/pkg-after.txt"
    left=$(comm -13 "$out/pkg-before.txt" "$out/pkg-after.txt" 2>/dev/null)
    if [ "$code" != 0 ]; then
        result FAIL "removing it failed (exit $code; pkg-remove.txt)"
    elif [ ! -f "$out/pkg-before.txt" ]; then
        result FAIL "no pkg-before.txt from the install to compare with"
    elif [ -n "$left" ]; then
        result FAIL "left behind: $(tr '\n' ' ' <<<"$left")"
    elif grep -q featherplay /usr/share/applications/mimeinfo.cache 2>/dev/null; then
        result FAIL "the desktop database still names featherplay"
    else
        result PASS "removed; nothing of featherplay left outside the user's home"
    fi
fi
exit $failed
