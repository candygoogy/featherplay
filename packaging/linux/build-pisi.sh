#!/usr/bin/env bash
# Package the x86_64 archive made by build-linux.sh into a .pisi package, offline and
# without Docker or a Pisi container image so releases cannot break if an upstream image
# changes or disappears. check.py verifies the package file by file against the archive
# before it gets a release filename; the Pisi Linux test rig installs, runs and removes
# the resulting package in a real Pisi container.
#
# Usage: packaging/linux/build-pisi.sh <directory containing featherplay-x86_64.tar.gz>
# Needs Python 3 and the usual Linux archive tools (tar, sha1sum, sed).
set -euo pipefail

recipe=$(cd "$(dirname "$0")/pisi" && pwd)
out=$(cd "${1:?usage: build-pisi.sh <archive directory>}" && pwd)
archive=$out/featherplay-x86_64.tar.gz
[ -f "$archive" ] || { echo "build-pisi: no $archive" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Use the version and date stamped into the archive. PiSi treats matching release
# numbers as a reinstall, even if the version changed. Reserve three digits per part.
tar -xzf "$archive" -C "$work"
meta=$work/featherplay/share/metainfo/dev.candygoogy.featherplay.metainfo.xml
version=$(sed -n 's/.*<release version="\([^"]*\)".*/\1/p' "$meta")
date=$(sed -n 's/.*<release .*date="\([^"]*\)".*/\1/p' "$meta")
[[ $version =~ ^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}$ && $date =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] ||
    { echo "Invalid AppStream release in $meta" >&2; exit 1; }
IFS=. read -r major minor patch <<<"$version"
release=$((10#$major * 1000000 + 10#$minor * 1000 + 10#$patch))
sha1=$(sha1sum "$archive" | cut -d' ' -f1)
sed -e "s/@VERSION@/$version/g" -e "s/@DATE@/$date/g" -e "s/@RELEASE@/$release/g" \
    -e "s/@SHA1@/$sha1/g" "$recipe/pspec.xml.in" >"$work/pspec.xml"

export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || true)}
python3 "$recipe/pack.py" "$work"
python3 "$recipe/check.py" "$work" "$version" "$release"

package=$out/featherplay-$version.x86_64.pisi
mv "$work/package.pisi" "$package"
ls -l "$package"
