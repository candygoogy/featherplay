"""Build a PiSi 1.2 package directly from the extracted release archive and rendered pspec.xml.

Packing runs completely offline with Python's standard library so releases never depend on
Docker Hub or a moving Pisi container image. check.py verifies the output file by file, and
the Pisi Linux test rig installs, runs and removes the resulting package with real `pisi`.
"""

import calendar
from copy import deepcopy
import hashlib
import io
import os
from pathlib import Path
import sys
import tarfile
import time
import xml.etree.ElementTree as ET
import zipfile


def file_type_for(rel_path, path_rules):
    """Match a relative path (no leading slash) against pspec.xml's Package/Files rules."""
    abs_path = "/" + rel_path
    best_len = -1
    best_type = "data"
    for rule_path, rule_type in path_rules:
        if abs_path == rule_path or abs_path.startswith(rule_path.rstrip("/") + "/"):
            if len(rule_path) > best_len:
                best_len = len(rule_path)
                best_type = rule_type
    return best_type


def collect_files(source):
    """Return sorted list of (rel_path, mode, data_bytes) to place in install.tar.xz."""
    entries = {
        "usr/bin/featherplay": (0o755, (source / "featherplay").read_bytes()),
        "usr/share/doc/featherplay/LICENSE": (0o644, (source / "LICENSE").read_bytes()),
        "usr/share/doc/featherplay/THIRD_PARTY.md": (0o644, (source / "THIRD_PARTY.md").read_bytes()),
        "usr/share/featherplay/package": (0o644, b"pisi\n"),
    }
    for path in sorted((source / "share").rglob("*")):
        if path.is_file():
            rel = "usr/" + path.relative_to(source).as_posix()
            entries[rel] = (0o644, path.read_bytes())
    return [(rel, mode, data) for rel, (mode, data) in sorted(entries.items())]


def build_install_tar_xz(entries, mtime):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:xz", format=tarfile.GNU_FORMAT) as tf:
        for rel, mode, data in entries:
            info = tarfile.TarInfo(name=rel)
            info.size = len(data)
            info.mode = mode
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            info.mtime = mtime
            tf.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def build_files_xml(entries, path_rules):
    root = ET.Element("Files")
    for rel, mode, data in entries:
        f = ET.SubElement(root, "File")
        ET.SubElement(f, "Path").text = rel
        ET.SubElement(f, "Type").text = file_type_for(rel, path_rules)
        ET.SubElement(f, "Size").text = str(len(data))
        ET.SubElement(f, "Uid").text = "0"
        ET.SubElement(f, "Gid").text = "0"
        ET.SubElement(f, "Mode").text = f"0{mode:o}"
        ET.SubElement(f, "Hash").text = hashlib.sha1(data).hexdigest()
    ET.indent(root, space="    ")
    return (ET.tostring(root, encoding="unicode") + "\n").encode("utf-8")


def build_metadata_xml(spec_root, installed_size, install_tar_hash):
    src = spec_root.find("Source")
    pkg = spec_root.find("Package")
    history = spec_root.find("History")

    meta_root = ET.Element("PISI")

    def copy_source(parent):
        el = ET.SubElement(parent, "Source")
        for tag in ("Name", "Homepage", "Packager"):
            node = src.find(tag)
            if node is not None:
                el.append(deepcopy(node))
        return el

    copy_source(meta_root)

    out_pkg = ET.SubElement(meta_root, "Package")
    ET.SubElement(out_pkg, "Name").text = pkg.findtext("Name")

    summary = ET.SubElement(out_pkg, "Summary", {"xml:lang": "en"})
    summary.text = pkg.findtext("Summary") or src.findtext("Summary")
    desc = ET.SubElement(out_pkg, "Description", {"xml:lang": "en"})
    desc.text = pkg.findtext("Description") or src.findtext("Description")

    for tag in ("IsA", "PartOf", "License"):
        nodes = pkg.findall(tag) or src.findall(tag)
        for n in nodes:
            out_pkg.append(deepcopy(n))

    for tag in ("RuntimeDependencies", "Files"):
        node = pkg.find(tag)
        if node is not None:
            out_pkg.append(deepcopy(node))

    if history is not None:
        out_pkg.append(deepcopy(history))

    ET.SubElement(out_pkg, "BuildHost").text = "featherplay"
    ET.SubElement(out_pkg, "Distribution").text = "PisiLinux"
    ET.SubElement(out_pkg, "DistributionRelease").text = "2.0"
    ET.SubElement(out_pkg, "Architecture").text = "x86_64"
    ET.SubElement(out_pkg, "InstalledSize").text = str(installed_size)
    ET.SubElement(out_pkg, "InstallTarHash").text = install_tar_hash
    ET.SubElement(out_pkg, "PackageFormat").text = "1.2"
    copy_source(out_pkg)

    ET.indent(meta_root, space="    ")
    return (ET.tostring(meta_root, encoding="unicode") + "\n").encode("utf-8")


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: pack.py <work dir>")
    work = Path(sys.argv[1])
    source = work / "featherplay"
    spec_root = ET.parse(work / "pspec.xml").getroot()

    date_str = spec_root.findtext("History/Update/Date") or "1980-01-01"
    epoch_env = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch_env and epoch_env.isdigit():
        mtime = int(epoch_env)
    else:
        mtime = calendar.timegm(time.strptime(date_str, "%Y-%m-%d"))
    # ZIP timestamps start at 1980-01-01.
    zip_time = time.gmtime(max(mtime, 315532800))[:6]

    path_rules = [
        (p.text.strip(), p.get("fileType", "data"))
        for p in spec_root.findall("Package/Files/Path")
        if p.text
    ]

    entries = collect_files(source)
    installed_size = sum(len(data) for _, _, data in entries)
    install_tar_xz = build_install_tar_xz(entries, mtime)
    install_tar_hash = hashlib.sha1(install_tar_xz).hexdigest()
    files_xml = build_files_xml(entries, path_rules)
    metadata_xml = build_metadata_xml(spec_root, installed_size, install_tar_hash)

    with zipfile.ZipFile(work / "package.pisi", "w") as zf:
        for name, data, compress in (
            ("files.xml", files_xml, zipfile.ZIP_DEFLATED),
            ("metadata.xml", metadata_xml, zipfile.ZIP_DEFLATED),
            ("install.tar.xz", install_tar_xz, zipfile.ZIP_STORED),
        ):
            zi = zipfile.ZipInfo(filename=name, date_time=zip_time)
            zi.compress_type = compress
            zi.external_attr = 0o100644 << 16
            zf.writestr(zi, data)


if __name__ == "__main__":
    main()
