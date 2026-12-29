// The download: version 0.13.0, the files on the v0.13.0 release (built by release.yml on
// 29 December 2026). Each file links straight to its download; the release page has the
// checksums and notes. We measured memory, CPU and warm starts for 0.12.0 on 28 December.
// We built the exe on the measuring PC with the release code and keys before the release
// files were available. Click to sound is still 0.8.0's, from 27 November.
//
// Two ways to get it: the per-user installer (recommended: no admin prompt, a Start menu
// entry, an uninstaller that removes everything) and the portable exe. A file's bytes are
// null until it's measured, shown as a dash. Set a file to null to leave it out; the
// download card (Download.astro) and every size on the page read from here.
//
// The experimental Linux build (from 0.3.0): an AppImage and a .tar.gz for x86_64 and for
// aarch64 (release.yml's build-linux), from 0.11.0 a .deb and an .rpm for each too, and
// from 0.13.0 a .pisi for x86_64. The card offers the x86_64 AppImage, links the x86_64 packages beside it once
// `deb`, `rpm` and `pisi` are set, and points to the release page for the rest; the first screen's
// Download gets the aarch64 AppImage where the page can tell it runs on one. Its links read
// `version` as the Windows files' do.

import { links } from "./links";

export type ReleaseFile = {
  /** The file's name on the release page. */
  name: string;
  /** Null until the file exists and is measured. */
  bytes: number | null;
  /** The same in MB as Windows counts them (1,048,576 bytes), to two decimals. */
  sizeMB: number | null;
  url: string;
};

export type Release = {
  version: string;
  /** The release page, for every file and the checksums. */
  url: string;
  installer: ReleaseFile | null;
  portable: ReleaseFile | null;
  /** The experimental Linux build, or null to leave it out. */
  linux: LinuxBuild | null;
  /** The size of the first option offered whose size is known (for search engines). */
  sizeMB: number;
};

export type LinuxBuild = {
  /** The one the card offers directly: the x86_64 AppImage. */
  appImage: ReleaseFile;
  /** The aarch64 AppImage, or null if there is none. */
  appImageArm: ReleaseFile | null;
  /** Every Linux file on the release, the AppImage first. */
  files: ReleaseFile[];
  /** This version's release page, with the .tar.gz and the aarch64 files. */
  page: string;
  /** The x86_64 .deb (Ubuntu, Debian), or null while the release has none. */
  deb: ReleaseFile | null;
  /** The x86_64 .rpm (Fedora, openSUSE), or null while the release has none. */
  rpm: ReleaseFile | null;
  /** The x86_64 .pisi (Pisi Linux), or null while the release has none. */
  pisi: ReleaseFile | null;
};

const releases = links.releases;
const version = "0.13.0";
/** Bytes as MB the way Windows counts them (1,048,576 bytes), to two decimals. */
export const toMB = (bytes: number): number => Math.round((bytes / 1_048_576) * 100) / 100;
const file = (name: string, bytes: number | null): ReleaseFile => ({
  name,
  bytes,
  sizeMB: bytes == null ? null : toMB(bytes),
  url: `${releases}/download/v${version}/${name}`,
});
const installer: ReleaseFile | null = file(`featherplay-setup-${version}.exe`, 17_043_016);
const portable: ReleaseFile | null = file("featherplay.exe", 46_916_096);
const linuxFiles = [
  file("featherplay-x86_64.AppImage", 22_305_272),
  file("featherplay-x86_64.tar.gz", 22_745_421),
  file("featherplay-aarch64.AppImage", 21_432_840),
  file("featherplay-aarch64.tar.gz", 21_605_862),
];
// The x86_64 packages (the aarch64 ones are on the release page).
const deb: ReleaseFile | null = file(`featherplay_${version}_amd64.deb`, 17_090_296);
const rpm: ReleaseFile | null = file(`featherplay-${version}.x86_64.rpm`, 17_002_889);
const pisi: ReleaseFile | null = file(`featherplay-${version}.x86_64.pisi`, 16_799_147);
const linux: LinuxBuild | null = {
  appImage: linuxFiles[0],
  appImageArm: linuxFiles[2],
  files: [...linuxFiles, ...[deb, rpm, pisi].filter((f): f is ReleaseFile => f != null)],
  page: `${releases}/tag/v${version}`,
  deb,
  rpm,
  pisi,
};

export const release: Release = {
  version,
  url: releases,
  installer,
  portable,
  linux,
  sizeMB: [installer, portable].find((f) => f?.sizeMB != null)?.sizeMB ?? 0,
};

/** A file's size as the card shows it: "10.13 MB", or a dash while it isn't known. */
export const sizeLabel = (f: ReleaseFile): string => (f.sizeMB == null ? "\u2013" : `${f.sizeMB.toFixed(2)} MB`);

export type DownloadOption = {
  id: "installer" | "portable";
  title: string;
  note: string;
  action: string;
  file: ReleaseFile;
  /** The one to press: the installer when there is one. */
  primary: boolean;
};

/** What the download card offers, the recommended one first. */
export function downloadOptions(r: Release = release): DownloadOption[] {
  const out: DownloadOption[] = [];
  if (r.installer)
    out.push({
      id: "installer",
      title: "Installer",
      note: "Installs just for you, with no admin prompt. Adds featherplay to the Start menu.",
      action: "Download the installer",
      file: r.installer,
      primary: true,
    });
  if (r.portable)
    out.push({
      id: "portable",
      title: "Portable exe",
      note: "One file, nothing to install. Keep it anywhere and run it.",
      action: "Download the exe",
      file: r.portable,
      primary: out.length === 0,
    });
  return out;
}

/** A system the first screen's Download can tell (src/scripts/boot.js sets it on the root as
 *  data-os before the first paint). Anything else (a Mac, a phone, no script) is sent to the
 *  Download section. */
export type HeroOs = "windows" | "linux" | "linux-arm";

export type HeroPick = {
  os: HeroOs;
  file: ReleaseFile;
  /** The other system there is a build for, named under the button ("Also for Linux"). */
  also: "Windows" | "Linux" | null;
};

export const linuxTesting = "Automatic tests cover Ubuntu, Debian, Fedora, Arch and Pisi Linux. Weekly tests also cover openSUSE Leap 16.0 and Tumbleweed.";

/** The Linux row's packages, each with the systems it's for: the .deb, the .rpm, then
 *  the .pisi, those the release has. */
export function linuxPackages(l: LinuxBuild): { file: ReleaseFile; label: string; systems: string }[] {
  const out: { file: ReleaseFile; label: string; systems: string }[] = [];
  if (l.deb) out.push({ file: l.deb, label: ".deb", systems: "Ubuntu and Debian" });
  if (l.rpm) out.push({ file: l.rpm, label: ".rpm", systems: "Fedora, openSUSE" });
  if (l.pisi) out.push({ file: l.pisi, label: ".pisi", systems: "Pisi Linux" });
  return out;
}

/** What the first screen's Download gets on each system it can tell: the installer (else the
 *  exe) on Windows, the AppImage for the machine on Linux. A system with no file isn't listed. */
export function heroPicks(r: Release = release): HeroPick[] {
  const win = r.installer ?? r.portable;
  const out: HeroPick[] = [];
  if (win) out.push({ os: "windows", file: win, also: r.linux ? "Linux" : null });
  if (r.linux) out.push({ os: "linux", file: r.linux.appImage, also: win ? "Windows" : null });
  if (r.linux?.appImageArm) out.push({ os: "linux-arm", file: r.linux.appImageArm, also: win ? "Windows" : null });
  return out;
}
