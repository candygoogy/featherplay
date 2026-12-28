#!/usr/bin/env bash
# Package the x86_64 archive made by build-linux.sh. No compilation or repository access.
# Usage: packaging/linux/build-pisi.sh <directory containing featherplay-x86_64.tar.gz>
# Needs Docker, Python 3 and the usual Linux archive tools.
set -euo pipefail

recipe=$(cd "$(dirname "$0")/pisi" && pwd)
out=$(cd "${1:?usage: build-pisi.sh <archive directory>}" && pwd)
archive=$out/featherplay-x86_64.tar.gz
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

# Give PiSi a populated source cache. Mount only its inputs, all read-only. The sole
# output goes to stdout so the host can check it before it gets a release filename.
docker run --rm --network none \
    -v "$archive:/var/cache/pisi/archives/featherplay-x86_64.tar.gz:ro" \
    -v "$work/pspec.xml:/recipe/pspec.xml:ro" -v "$recipe/actions.py:/recipe/actions.py:ro" \
    -w /build "$(cat "$recipe/image")" bash -ec '
        pisi bi --ignore-safety /recipe/pspec.xml >&2
        set -- *.pisi
        test "$#" = 1
        cat "$1"
    ' >"$work/package.pisi"

python3 "$recipe/check.py" "$work" "$version" "$release"
package=$out/featherplay-$version.x86_64.pisi
mv "$work/package.pisi" "$package"
ls -l "$package"
