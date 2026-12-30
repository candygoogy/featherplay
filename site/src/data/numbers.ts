// The same PC, one player at a time playing a song on repeat with its window minimised.
// Count all the player's processes. Average private memory in MB of 1,048,576 bytes.
// CPU is the share of the whole machine (CPU seconds over elapsed seconds over 16 logical
// processors). For featherplay we convert processor cycles to seconds.
// We measured featherplay 0.12.0 on 28 December 2026. We built the exe on the measuring PC
// from the release code with the build keys, before the release files were available.
// The table uses the median of three runs drawing with the graphics card, the default.
// We also ran it once drawing with the processor. The default window was 1280 × 830 at 150%.
// Pear Desktop and Edge are from 1 November 2026. Only featherplay had its timings measured.
// The method page lists the files by their paths within the measurements, kept outside the repo.

export type Metric =
  | "memoryMB"
  | "memoryPausedMB"
  | "cpuPlayingPct"
  | "cpuPausedPct"
  | "processes"
  | "startToSoundS"
  | "clickToSoundS"
  | "downloadMB";
/** The measures that are a single number (processes are a range). */
export type NumericMetric = Exclude<Metric, "processes">;
/** The measures only featherplay has: null for the others. */
export type Timing = "startToSoundS" | "clickToSoundS";

export const metrics: Metric[] = [
  "memoryMB",
  "memoryPausedMB",
  "cpuPlayingPct",
  "cpuPausedPct",
  "processes",
  "startToSoundS",
  "clickToSoundS",
  "downloadMB",
];

export type App = "featherplay" | "Pear Desktop" | "YouTube Music in Edge";

export type Figure = {
  app: App;
  version: string;
  /** Private memory, all processes, a song playing, window minimised (5 minutes). */
  memoryMB: number;
  /** The same with the song paused (3 minutes). */
  memoryPausedMB: number;
  cpuPlayingPct: number;
  cpuPausedPct: number;
  /** How many processes it ran, fewest and most seen. */
  processes: { min: number; max: number };
  /** Seconds from the process starting to the first sound of the song it resumes (median);
   *  null where it wasn't part of the measurement. */
  startToSoundS: number | null;
  /** Seconds from a click on a song's play button to its first sound (median); null where it
   *  wasn't part of the measurement. */
  clickToSoundS: number | null;
  /** What you download to install it; 0 for a browser that comes with Windows. */
  downloadMB: number;
  /** What the download is, in a few words. */
  download: string;
  sources: Record<Metric, string | null>;
};

import { release } from "./release";

const M = "measurements/";
const FINAL = `${M}final-2026-11-01.md`;
const runs = (playing: string, paused: string): Record<Metric, string | null> => ({
  memoryMB: `${M}${playing}`,
  memoryPausedMB: `${M}${paused}`,
  cpuPlayingPct: `${M}${playing}`,
  cpuPausedPct: `${M}${paused}`,
  processes: `${M}${playing}`,
  startToSoundS: null,
  clickToSoundS: null,
  downloadMB: FINAL,
});
// table.py labels 0.12.0 as B. The starts and the runs with Home shown also include
// 0.11.1 (A). The site's five-minute runs have their own files, separate from the shorter runs.
const V0120 = `${M}final-0120/raw/`;
const RUNS = `${V0120}table-B-{1,2,3}`;
const V080 = `${M}final-1127b/`;
const V020 = `${M}final-0.2.0/`;

/** Click to sound was last measured for this version. */
export const clicksFrom = { version: "0.8.0", date: "27 November" };

/** Twelve starts after one warm-up. The clicks and their breakdown are 0.8.0's. */
export const timings = {
  startToSoundS: { median: 0.1905, min: 0.171, max: 0.254, n: 12 },
  clickToSoundS: { median: 0.0265, min: 0.001, max: 0.371, n: 12 },
  /** Clicks on a song the pointer rested on first, and clicks straight away (6 each). */
  hovered: { median: 0.005, min: 0.001, max: 0.01, n: 6 },
  notHovered: { median: 0.2495, min: 0.043, max: 0.371, n: 6 },
  /** The same 12 clicks by what was ready before them: the song prepared ahead while another
   *  played, only the hover's own work, or nothing (cold). */
  preparedAhead: { median: 0.026, min: 0.001, max: 0.371, n: 10 },
  hoveredOnly: { median: 0.01, min: 0.01, max: 0.01, n: 1 },
  cold: { median: 0.27, min: 0.27, max: 0.27, n: 1 },
};

/** One run drawing with the processor. Private memory averaged 92.54 MB playing and
 *  92.12 MB paused. Only the graphics card mode releases memory when minimised. */
export const processorMode = {
  memoryMB: 93,
  memoryPausedMB: 92,
  cpuPlayingPct: 0.0344,
  cpuPausedPct: 0.0001,
  source: `${V0120}table-B-processor-{playing,paused}.csv`,
};

/** After the first six samples, average the remaining 54 in each playing run.
 *  Take the median of the three graphics card runs and the one processor result. */
export const settledMemoryMB = { gpu: 20.7, processor: 92.4 };

/** Home visible and playing for 60 seconds. Median of three runs with the graphics card.
 *  Task Manager's private working set was 91.0 MB and dedicated graphics memory was 125.1 MB. */
export const shownWindow = {
  gpu: { taskManagerMB: 91, gpuMB: 125 },
  source: `${V0120}table-rest.jsonl`,
};

/** One extra run of 0.2.0 with the sound features on (Equalizer Bass, Even out loudness Light,
 *  Skip silence Start and end, Crossfade 5 s): beside the table, not in it, and not repeated
 *  for later versions. */
export const withProcessing = {
  memoryMB: 56,
  cpuPlayingPct: 0.087,
  source: `${V020}csv/processing-1-playing.csv`,
};

export const figures: Figure[] = [
  {
    app: "featherplay",
    // The version measured (the README's table says the same), drawing with the graphics card,
    // its default. Only the download is release.ts's.
    version: "0.12.0",
    // 27.6 MB (27.4 to 28.0) and 20.4 MB (20.1 to 20.6).
    memoryMB: 28,
    memoryPausedMB: 20,
    // Cycles from table-passes.jsonl. The table shows playing CPU to three decimal places.
    cpuPlayingPct: 0.0344,
    cpuPausedPct: 0.0001,
    processes: { min: 1, max: 1 },
    startToSoundS: timings.startToSoundS.median,
    // 0.8.0's (clicksFrom): not measured again.
    clickToSoundS: timings.clickToSoundS.median,
    // The installer (release.ts, the current release's); the portable exe is the other option.
    downloadMB: release.installer!.sizeMB!,
    download: "the installer",
    sources: {
      memoryMB: `${RUNS}-playing.csv`,
      memoryPausedMB: `${RUNS}-paused.csv`,
      cpuPlayingPct: `${V0120}table-passes.jsonl`,
      cpuPausedPct: `${V0120}table-passes.jsonl`,
      processes: `${V0120}table-passes.jsonl`,
      startToSoundS: `${V0120}table-starts.csv`,
      clickToSoundS: `${V080}csv/clicks-gpu-{A,B}.csv`,
      downloadMB: `The v${release.version} release's files`,
    },
  },
  {
    app: "Pear Desktop",
    version: "3.12.0",
    memoryMB: 798,
    memoryPausedMB: 782,
    cpuPlayingPct: 0.17,
    cpuPausedPct: 0.05,
    processes: { min: 6, max: 7 },
    startToSoundS: null,
    clickToSoundS: null,
    downloadMB: 274,
    download: "the installer",
    sources: runs("pear_final-playing-2026-11-01_2026-11-01_1918.csv", "pear_final-paused-2026-11-01_2026-11-01_1924.csv"),
  },
  {
    app: "YouTube Music in Edge",
    version: "156.0.4314.58",
    memoryMB: 988,
    memoryPausedMB: 973,
    cpuPlayingPct: 0.14,
    cpuPausedPct: 0.018,
    // All 96 samples in the two runs used here had nine. The stalled run reached eleven.
    processes: { min: 9, max: 9 },
    startToSoundS: null,
    clickToSoundS: null,
    downloadMB: 0,
    download: "nothing, Edge comes with Windows",
    sources: runs("edge_final-playing3_2026-11-01_1946.csv", "edge_final-paused_2026-11-01_1952.csv"),
  },
];

export const figureFor = (app: App) => figures.find((f) => f.app === app)!;

/** A figure as one number: a range of processes by its upper end; null where it wasn't
 *  part of the measurement. */
export const valueOf = (f: Figure, m: Metric): number | null => (m === "processes" ? f.processes.max : f[m]);

/** How many times less featherplay uses than `app`, to the nearest whole time. */
export const timesLess = (m: Exclude<NumericMetric, Timing>, app: App): number =>
  Math.round(figureFor(app)[m] / figureFor("featherplay")[m]);

/** What each group of Pear's entries adds up to: how many, and how many bytes. */
export function leftOutTotals(group: LeftOut): { entries: number; bytes: number } {
  const list = installFolders.pear.entries.filter((e) => e.group === group);
  return { entries: list.length, bytes: list.reduce((n, e) => n + e.bytes, 0) };
}

// The two install folders ("What featherplay leaves out"): Pear Desktop 3.12.0.0 as it sits
// on the measuring PC, and featherplay's portable exe. Sizes in bytes.
// From 0.12.0 the exe includes the runtime. Inno Setup adds the licence notices, an
// uninstaller (estimated from Inno 6.7.4's Setup.e32) and a small log. Use the measured
// 0.12.0 exe for this estimate until the downloads catch up.
// Each of Pear's entries is tagged with what it's there for, where that's clear from the
// file: Chromium (the browser engine and its pieces), Electron (the app shell and the web
// app it runs) or video (media decoding and the software graphics fallback).
export type LeftOut = "chromium" | "electron" | "video";
export type FolderEntry = { name: string; bytes: number; files?: number; group?: LeftOut };
export const installFolders = {
  source: "site/pear-install-folder-2026-11-01.md",
  pear: {
    path: ["Programs", "youtube-music"],
    files: 105,
    bytes: 415_193_750,
    // As Explorer sorts them: folders first, then files by name.
    entries: [
      { name: "locales", bytes: 49_471_498, files: 55, group: "chromium" },
      { name: "resources", bytes: 43_837_504, files: 31, group: "electron" },
      { name: "chrome_100_percent.pak", bytes: 119_889, group: "chromium" },
      { name: "chrome_200_percent.pak", bytes: 197_073, group: "chromium" },
      { name: "d3dcompiler_47.dll", bytes: 4_741_488, group: "chromium" },
      { name: "dxcompiler.dll", bytes: 25_634_304, group: "chromium" },
      { name: "dxil.dll", bytes: 1_509_760, group: "chromium" },
      { name: "ffmpeg.dll", bytes: 3_057_152, group: "video" },
      { name: "icudtl.dat", bytes: 10_876_560, group: "chromium" },
      { name: "libEGL.dll", bytes: 478_208, group: "chromium" },
      { name: "libGLESv2.dll", bytes: 7_998_464, group: "chromium" },
      { name: "LICENSE.electron.txt", bytes: 1_096, group: "electron" },
      { name: "LICENSES.chromium.html", bytes: 20_367_095, group: "chromium" },
      { name: "resources.pak", bytes: 6_876_382, group: "chromium" },
      { name: "snapshot_blob.bin", bytes: 346_432, group: "chromium" },
      { name: "Uninstall YouTube Music.exe", bytes: 162_251 },
      { name: "v8_context_snapshot.bin", bytes: 721_176, group: "chromium" },
      { name: "vk_swiftshader.dll", bytes: 5_520_384, group: "video" },
      { name: "vk_swiftshader_icd.json", bytes: 106, group: "video" },
      { name: "vulkan-1.dll", bytes: 925_696, group: "video" },
      { name: "YouTube Music.exe", bytes: 232_351_232, group: "electron" },
    ] as FolderEntry[],
  },
  featherplay: {
    path: ["Downloads"],
    files: 1,
    bytes: release.portable?.bytes ?? 0,
    entries: [{ name: "featherplay.exe", bytes: release.portable?.bytes ?? 0 }] as FolderEntry[],
    installed: {
      exeBytes: release.portable?.bytes ?? 0,
      uninstallerBytes: 4_427_264,
      // LICENSE and THIRD_PARTY.md ship as text files beside the installed exe.
      noticeBytes: 1_067 + 380_498,
      source: "installer.md",
    },
  },
};
