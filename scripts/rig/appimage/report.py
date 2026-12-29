"""Summarise all rig-appimage-* artifacts into one step summary table and set the report status."""

import os
from pathlib import Path
import sys


def parse_kv(path):
    data = {}
    if not path.is_file():
        return data
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            data[k.strip()] = v.strip()
    return data


def read_upgrade_changes(path, limit=25):
    if not path.is_file():
        return []
    lines = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("  "):
            lines.append(line.strip())
            if len(lines) >= limit:
                lines.append("...")
                break
    return lines


def short_digest(digest):
    if "@" in digest:
        digest = digest.split("@", 1)[1]
    if digest.startswith("sha256:"):
        return digest[:19]
    return digest[:19]


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: report.py <artifacts dir>")
    root = Path(sys.argv[1])
    event = os.environ.get("EVENT_NAME", "")
    scope = os.environ.get("RIG_SCOPE", "full")
    distros_result = os.environ.get("DISTROS_RESULT", "success")
    bare_result = os.environ.get("BARE_RESULT", "success")
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    strict_upstream = (
        os.environ.get("RIG_FAIL_ON_UPSTREAM") == "1"
        or event == "schedule"
        or (event == "workflow_dispatch" and scope != "push")
    )

    rows = []
    details = []
    our_faults = []
    upstream_issues = []

    # A strict run can fail a job for an outage. Keep the job failure separate
    # from package faults and let the artifact explain the verdict.
    job_failed = any(result not in ("", "success") for result in (distros_result, bare_result))

    subdirs = sorted(p for p in root.iterdir() if p.is_dir()) if root.is_dir() else []
    for subdir in subdirs:
        verdict_file = subdir / "verdict.txt"
        if verdict_file.is_file():
            v = parse_kv(verdict_file)
            verdict = v.get("verdict", "UNKNOWN")
            system = v.get("system", subdir.name)
            arch = v.get("arch", "?")
            image = v.get("image", "?")
            digest = short_digest(v.get("digest", "unknown"))
            image_date = v.get("image_date", "unknown")
            upgrade = v.get("upgrade", "not recorded")
            reason = v.get("reason", "")
            stage = v.get("stage", "")

            rows.append((system, arch, image, f"`{digest}` ({image_date})", verdict, upgrade, reason))
            if verdict != "PASS":
                changes = read_upgrade_changes(subdir / "upgrade.txt")
                change_note = ", ".join(changes[:6]) if changes else "no package changes recorded"
                msg = f"{system} ({arch}, {image} {digest} {image_date}): {verdict} at {stage} - {reason} [upgrade: {upgrade}; changed: {change_note}]"
                if not verdict.startswith("UPSTREAM_"):
                    our_faults.append(msg)
                    print(f"::error::{msg}")
                else:
                    upstream_issues.append(msg)
                    level = "error" if strict_upstream else "warning"
                    print(f"::{level}::{msg}")
                details.append((f"{system} ({arch})", verdict, reason, upgrade, changes))
        elif (subdir / "results.txt").is_file():
            text = (subdir / "results.txt").read_text(encoding="utf-8", errors="replace").strip()
            first = text.splitlines()[0] if text else "no results"
            ok = first.startswith("PASS")
            verdict = "PASS" if ok else "OUR_FAULT"
            rows.append((subdir.name, "x86_64", "ubuntu:22.04 (bare)", "-", verdict, "-", first))
            if not ok:
                msg = f"{subdir.name}: {first}"
                our_faults.append(msg)
                print(f"::error::{msg}")
                details.append((subdir.name, verdict, first, "-", []))
        else:
            msg = f"{subdir.name}: missing verdict.txt and results.txt"
            our_faults.append(msg)
            print(f"::error::{msg}")
            rows.append((subdir.name, "?", "?", "-", "MISSING", "-", "no verdict produced"))

    md = ["## Linux test rig summary", ""]
    if not rows:
        md.append("No distribution artifacts were downloaded.")
        our_faults.append("no distribution artifacts were downloaded")
    else:
        md.append("| System | Arch | Image | Digest (date) | Verdict | Upgrade | Details |")
        md.append("|---|---|---|---|---|---|---|")
        for r in rows:
            esc = [c.replace("|", "\\|") for c in r]
            md.append("| " + " | ".join(esc) + " |")
        if details:
            md.extend(["", "### Failures and upstream changes", ""])
            for name, verdict, reason, upgrade, changes in details:
                md.append(f"- **{name}** (`{verdict}`): {reason}")
                md.append(f"  - Upgrade: {upgrade}")
                if changes:
                    md.append("  - Packages changed: `" + "`, `".join(changes) + "`")

    output = "\n".join(md) + "\n"
    print(output)
    if summary_path:
        with open(summary_path, "a", encoding="utf-8") as fh:
            fh.write(output)

    if job_failed or our_faults:
        sys.exit(1)
    if strict_upstream and upstream_issues:
        sys.exit(1)


if __name__ == "__main__":
    main()
