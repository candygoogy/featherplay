"""Compare the PiSi payload and file list with the release archive, without extracting it."""

import hashlib
from pathlib import Path
import sys
import tarfile
import xml.etree.ElementTree as ET
import zipfile


def check(condition, message):
    if not condition:
        raise SystemExit("build-pisi: " + message)


work = Path(sys.argv[1])
version, release = sys.argv[2:]
source = work / "featherplay"
binary = "usr/bin/featherplay"
expected = {
    binary: source / "featherplay",
    "usr/share/doc/featherplay/LICENSE": source / "LICENSE",
    "usr/share/doc/featherplay/THIRD_PARTY.md": source / "THIRD_PARTY.md",
    "usr/share/featherplay/package": None,
}
for path in (source / "share").rglob("*"):
    if path.is_file():
        expected["usr/" + path.relative_to(source).as_posix()] = path

app_id = "dev.candygoogy.featherplay"
for item in (f"applications/{app_id}.desktop", f"metainfo/{app_id}.metainfo.xml",
             f"icons/hicolor/256x256/apps/{app_id}.png", f"icons/hicolor/scalable/apps/{app_id}.svg"):
    check("usr/share/" + item in expected, f"missing from release archive: {item}")

with zipfile.ZipFile(work / "package.pisi") as package:
    check(sorted(package.namelist()) == ["files.xml", "install.tar.xz", "metadata.xml"],
          "unexpected package contents")
    meta = ET.fromstring(package.read("metadata.xml")).find("Package")
    check(meta.findtext("Name") == "featherplay" and meta.findtext("Architecture") == "x86_64"
          and meta.findtext("History/Update/Version") == version
          and meta.find("History/Update").get("release") == release, "wrong package identity")
    recipe = ET.parse(work / "pspec.xml").find("Package")
    deps = "RuntimeDependencies/Dependency"
    check([(d.text, d.attrib) for d in meta.findall(deps)] ==
          [(d.text, d.attrib) for d in recipe.findall(deps)], "wrong runtime dependencies")
    files = ET.fromstring(package.read("files.xml"))
    check(sorted(f.findtext("Path") for f in files) == sorted(expected), "wrong files.xml")
    with tarfile.open(fileobj=package.open("install.tar.xz"), mode="r|xz") as payload:
        for entry in payload:
            name = entry.name
            check(name in expected and entry.isfile(), f"unexpected file: {name}")
            check(entry.uid == entry.gid == 0 and entry.mode == (0o755 if name == binary else 0o644),
                  f"wrong owner or mode: {name}")
            path = expected.pop(name)
            data = path.read_bytes() if path else b"pisi\n"
            check(entry.size == len(data), f"wrong size: {name}")
            digest = hashlib.sha256(payload.extractfile(entry).read()).hexdigest()
            check(digest == hashlib.sha256(data).hexdigest(), f"wrong SHA256: {name}")
            print(f"{digest}  {name}")
    check(not expected, f"missing files: {sorted(expected)}")
