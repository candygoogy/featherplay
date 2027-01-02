import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { releases, songs, spaced } from "../../src/data/songs";
import { set as free } from "../../src/sets/free/songs";
import { clicksFrom, figures, metrics, processorMode, settledMemoryMB, shownWindow, timesLess, timings } from "../../src/data/numbers";
import { figureText } from "../../src/data/format";
import { release } from "../../src/data/release";
import { contrast, lyricInks, mix } from "../../src/data/colour";

const publicDir = new URL("../../public/", import.meta.url);
const banned = /youtube|ytm|google/i;

const sets = [["free", free]] as const;

describe("the song sets (src/sets/)", () => {
  it("the site shows the free set, the one set here", () => {
    expect(songs).toBe(free.songs);
    expect(readdirSync(new URL("../../src/sets/", import.meta.url)).sort()).toEqual(sets.map(([n]) => n).sort());
    // public/covers/ holds the set's covers and nothing else: a build ships the folder whole.
    expect(readdirSync(new URL("covers/", publicDir)).sort()).toEqual(free.songs.map((s) => s.cover.split("/").pop()).sort());
  });

  it("the free set: the six Creative Commons tracks the site showed before, each credited with its site and licence", () => {
    expect(free.songs.map((s) => s.artist)).toEqual(["Josh Woodward", "Josh Woodward", "Josh Woodward", "DoKashiteru feat. Snowflake", "Scott Buckley", "Scott Buckley"]);
    for (const s of free.songs) {
      const licence = s.credit[1][0];
      expect(typeof licence === "object" && licence.href, s.title).toMatch(/^https:\/\/creativecommons\.org\/licenses\/by\/[34]\.0\/$/);
      expect(free.credits.links?.[s.id]?.length, s.title).toBe(2);
    }
  });

  it("the free set plays each track whole, two encodings under public/music/", () => {
    for (const s of free.songs) {
      expect(s.clip, s.title).toEqual({ opus: `/music/${s.id}.webm`, m4a: `/music/${s.id}.m4a` });
      for (const f of [s.clip!.opus, s.clip!.m4a]) {
        const size = statSync(new URL(f.slice(1), publicDir)).size;
        // Whole songs at about 96 kbps (12 KB a second): the file's size agrees with the song's
        // length, so durationMs belongs to these encodes and not to the old clips.
        const kbps = (size * 8) / s.durationMs;
        expect(kbps, f).toBeGreaterThan(80);
        expect(kbps, f).toBeLessThan(120);
      }
      // Songs, not excerpts.
      expect(s.durationMs, s.title).toBeGreaterThan(150_000);
    }
    // The credits say how the files were made, as CC BY asks of a changed work.
    expect(free.credits.note).toMatch(/whole/);
    expect(free.credits.note).toMatch(/levelled/);
    expect(free.credits.note).toMatch(/transcoded/);
    expect(free.credits.note).not.toMatch(/excerpt|faded|trimmed/);
    expect(readdirSync(new URL("music/", publicDir)).sort()).toEqual(free.songs.flatMap((s) => [`${s.id}.m4a`, `${s.id}.webm`]).sort());
  });

  it("the free set's lyrics follow each song to its end, and it opens on two different lines of She Dreams in Blue", () => {
    for (const s of free.songs.filter((s) => s.lyrics.length)) {
      // Every sung line is there: the last one comes in the song's last quarter.
      expect(s.lyrics.at(-1)!.atMs, s.title).toBeGreaterThan(s.durationMs * 0.75);
      expect(s.lyrics.length, s.title).toBeGreaterThan(25);
    }
    expect(free.startMs).toBe(82_770);
    const at = free.songs[0].lyrics.findLastIndex((l) => l.atMs <= free.startMs);
    expect(free.songs[0].lyrics.slice(at, at + 2).map((l) => l.line)).toEqual(["Wait for it, it’s all she ever knew", "The background hum of city streets"]);
  });
});

describe.each(sets)("songs (%s)", (name, set) => {
  const songs = set.songs;
  it("has six songs with unique ids, each on a cover of its own (so releases are the songs, and no neighbours share one)", () => {
    expect(songs).toHaveLength(6);
    expect(new Set(songs.map((s) => s.id)).size).toBe(6);
    expect(new Set(songs.map((s) => s.cover)).size).toBe(6);
    expect(spaced(songs)).toEqual(songs);
    expect(spaced([...songs].reverse())).toEqual([...songs].reverse());
  });

  it("every song has ascending lyric times inside its duration", () => {
    for (const s of songs) {
      let last = -1;
      for (const l of s.lyrics) {
        expect(l.atMs, `${s.title}: "${l.line}"`).toBeGreaterThan(last);
        expect(l.atMs, `${s.title}: "${l.line}"`).toBeLessThan(s.durationMs);
        expect(l.line.trim()).not.toBe("");
        last = l.atMs;
      }
    }
  });

  it("starts on the first song, on its lyrics, inside it", () => {
    expect(set.startMs).toBeLessThan(songs[0].durationMs);
    expect(songs[0].lyrics.length).toBeGreaterThan(0);
    expect(songs[0].lyrics[0].atMs).toBeLessThan(set.startMs);
  });

  it("each playlist shows a cover of its own, of one of the set's songs", () => {
    const covers = set.playlists.map(([, id]) => songs.find((s) => s.id === id)?.cover);
    expect(covers.every(Boolean)).toBe(true);
    expect(new Set(covers).size).toBe(covers.length);
  });

  it("every cover colour gives AA contrast under the glow in both themes", () => {
    for (const s of songs) {
      // White text over the colour mixed 60 % into the dark ground...
      expect(contrast("#FFFFFF", mix(s.colour, "#0F0F0F", 0.6)), `${s.title} dark`).toBeGreaterThanOrEqual(4.5);
      // ...and the dark ink over the colour mixed 60 % into white.
      expect(contrast("#0F0F0F", mix(s.colour, "#FFFFFF", 0.6)), `${s.title} light`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("each cover's colour is its own", () => {
    expect(new Set(songs.map((s) => s.colour.toLowerCase())).size).toBe(songs.length);
  });

  it("every cover is an AVIF in public/covers/, at most 25 KB", () => {
    for (const s of songs) {
      expect(s.cover).toMatch(/^\/covers\/[\w-]+\.avif$/);
      const file = new URL(s.cover.slice(1), publicDir);
      expect(existsSync(file), s.cover).toBe(true);
      expect(statSync(file).size, s.cover).toBeLessThanOrEqual(25 * 1024);
      expect(readFileSync(file).subarray(4, 12).toString("latin1"), s.cover).toBe("ftypavif");
    }
  });

  it('no title, artist, line or text contains "YouTube", "YTM" or "Google"', () => {
    for (const s of songs) {
      expect(s.title).not.toMatch(banned);
      expect(s.artist).not.toMatch(banned);
      for (const l of s.lyrics) expect(`${l.line} ${l.ro ?? ""}`).not.toMatch(banned);
    }
    expect(JSON.stringify(set.credits)).not.toMatch(banned);
  });
});

describe("songs", () => {
  it("each cover shows once where covers stand side by side", () => {
    expect(releases).toEqual(songs);
  });

  it("rows of cards space the covers; where it can't be done, nothing is lost", () => {
    const same = [songs[0], { ...songs[1], cover: songs[0].cover }];
    expect(spaced(same)).toEqual(same);
  });

  it("public/ holds no raw downloads or unused lyrics", () => {
    const all = readdirSync(publicDir, { recursive: true }).map(String);
    expect(all.filter((f) => /raw|unused|novox|\.mp3$|\.flac$|\.wav$|\.lrc$/i.test(f))).toEqual([]);
  });

  it("public/covers/ holds every set's covers and nothing else (a build keeps only its set's)", () => {
    const used = new Set(sets.flatMap(([, set]) => set.songs.map((s) => s.cover.split("/").pop())));
    expect(readdirSync(new URL("covers/", publicDir)).sort()).toEqual([...used].sort());
  });
});

describe("figures", () => {
  it("covers featherplay, Pear Desktop and YouTube Music in Edge", () => {
    expect(figures.map((f) => f.app)).toEqual(["featherplay", "Pear Desktop", "YouTube Music in Edge"]);
  });

  it("uses 0.12.0's graphics card runs on 28 December 2026, 0.8.0's clicks and the other players' results from 1 November", () => {
    const by = Object.fromEntries(figures.map((f) => [f.app, f]));
    expect(by["featherplay"]).toMatchObject({
      version: "0.12.0",
      memoryMB: 28,
      memoryPausedMB: 20,
      cpuPlayingPct: 0.0344,
      cpuPausedPct: 0.0001,
      processes: { min: 1, max: 1 },
      startToSoundS: 0.1905,
      clickToSoundS: 0.0265,
      downloadMB: 17.18,
    });
    expect(by["Pear Desktop"]).toMatchObject({
      version: "3.12.0",
      memoryMB: 798,
      memoryPausedMB: 782,
      cpuPlayingPct: 0.17,
      cpuPausedPct: 0.05,
      processes: { min: 6, max: 7 },
      downloadMB: 274,
    });
    expect(by["YouTube Music in Edge"]).toMatchObject({
      version: "156.0.4314.58",
      memoryMB: 988,
      memoryPausedMB: 973,
      cpuPlayingPct: 0.14,
      cpuPausedPct: 0.018,
      processes: { min: 9, max: 9 },
      downloadMB: 0,
    });
    // The two timings are featherplay's alone; everything else is there for all three.
    for (const f of figures) {
      expect(f, f.app).not.toHaveProperty("provisional");
      for (const m of metrics) {
        if (f.app !== "featherplay" && (m === "startToSoundS" || m === "clickToSoundS")) expect(f[m], `${f.app} ${m}`).toBeNull();
        else expect(f[m], `${f.app} ${m}`).not.toBeNull();
      }
    }
  });

  it("keeps the warm starts, processor run and visible window separate from the minimised runs", () => {
    expect(timings.startToSoundS).toEqual({ median: 0.1905, min: 0.171, max: 0.254, n: 12 });
    expect(processorMode).toEqual({
      memoryMB: 93,
      memoryPausedMB: 92,
      cpuPlayingPct: 0.0344,
      cpuPausedPct: 0.0001,
      source: "measurements/final-0120/raw/table-B-processor-{playing,paused}.csv",
    });
    expect(settledMemoryMB).toEqual({ gpu: 20.7, processor: 92.4 });
    expect(shownWindow).toEqual({
      gpu: { taskManagerMB: 91, gpuMB: 125 },
      source: "measurements/final-0120/raw/table-rest.jsonl",
    });
  });

  it("every figure points at the files it was measured in, or at none where it wasn't measured", () => {
    for (const f of figures) {
      for (const m of metrics) {
        if (f[m as keyof typeof f] === null) expect(f.sources[m], `${f.app} ${m}`).toBeNull();
        // featherplay's download is the current release's file, not a measurement.
        else if (f.app === "featherplay" && m === "downloadMB") expect(f.sources[m]).toBe("The v0.14.2 release's files");
        else expect(f.sources[m], `${f.app} ${m}`).toMatch(/^measurements\/[^/]*final/);
      }
    }
    const raw = "measurements/final-0120/raw/";
    expect(figures[0].sources.memoryMB).toBe(`${raw}table-B-{1,2,3}-playing.csv`);
    expect(figures[0].sources.memoryPausedMB).toBe(`${raw}table-B-{1,2,3}-paused.csv`);
    expect(figures[0].sources.cpuPlayingPct).toBe(`${raw}table-passes.jsonl`);
    expect(figures[0].sources.cpuPausedPct).toBe(`${raw}table-passes.jsonl`);
    expect(figures[0].sources.processes).toBe(`${raw}table-passes.jsonl`);
    expect(figures[0].sources.startToSoundS).toBe(`${raw}table-starts.csv`);
    // Click to sound wasn't measured again: 0.8.0's clicks, and clicksFrom says so.
    expect(figures[0].sources.clickToSoundS).toMatch(/final-1127b\/csv\/clicks-gpu-/);
    expect(clicksFrom).toEqual({ version: "0.8.0", date: "27 November" });
    expect(figures[2].sources.cpuPlayingPct).toMatch(/edge_final-playing3_/);
  });

  it("featherplay uses less memory and CPU than either", () => {
    const [fp, ...others] = figures;
    for (const o of others) {
      expect(fp.memoryMB).toBeLessThan(o.memoryMB);
      expect(fp.cpuPlayingPct).toBeLessThan(o.cpuPlayingPct);
      expect(fp.cpuPausedPct).toBeLessThan(o.cpuPausedPct);
    }
  });

  it("works out how many times less featherplay uses, from the figures", () => {
    expect(timesLess("memoryMB", "Pear Desktop")).toBe(29);
    expect(timesLess("memoryMB", "YouTube Music in Edge")).toBe(35);
    expect(timesLess("cpuPlayingPct", "Pear Desktop")).toBe(5);
    expect(timesLess("cpuPlayingPct", "YouTube Music in Edge")).toBe(4);
    expect(timesLess("downloadMB", "Pear Desktop")).toBe(16);
  });

  it("reads each figure the way the page shows it", () => {
    const [fp, pear, edge] = figures;
    expect(figureText(fp, "memoryMB")).toBe("28 MB");
    expect(figureText(fp, "memoryPausedMB")).toBe("20 MB");
    expect(figureText(fp, "cpuPlayingPct")).toBe("0.034%");
    expect(figureText(fp, "cpuPausedPct")).toBe("0.0001%");
    expect(figureText(pear, "cpuPausedPct")).toBe("0.05%");
    expect(figureText(fp, "startToSoundS")).toBe("0.19 s");
    expect(figureText(fp, "clickToSoundS")).toBe("0.026 s");
    expect(figureText(pear, "startToSoundS")).toBe("—");
    expect(figureText(edge, "clickToSoundS")).toBe("—");
    expect(figureText(fp, "downloadMB")).toBe("17.18 MB");
    expect(figureText(pear, "downloadMB")).toBe("274 MB");
    expect(figureText(edge, "downloadMB")).toBe("None");
    expect(figureText(fp, "processes")).toBe("1");
    expect(figureText(pear, "processes")).toBe("6 to 7");
    expect(figureText(edge, "processes")).toBe("9");
  });
});

describe("release", () => {
  it("has a version, a size and a link", () => {
    expect(release.version).toMatch(/^\d+\.\d+\.\d+/);
    expect(release.sizeMB).toBeGreaterThan(0);
    expect(release.url).toMatch(/^https:\/\//);
  });
  it("lists the Linux files release.yml builds, at this version, the x86_64 AppImage first", () => {
    const linux = release.linux!;
    expect(linux.files.map((f) => f.name)).toEqual([
      "featherplay-x86_64.AppImage",
      "featherplay-x86_64.tar.gz",
      "featherplay-aarch64.AppImage",
      "featherplay-aarch64.tar.gz",
      `featherplay_${release.version}_amd64.deb`,
      `featherplay-${release.version}.x86_64.rpm`,
      `featherplay-${release.version}.x86_64.pisi`,
    ]);
    expect(linux.appImage).toBe(linux.files[0]);
    expect(linux.appImageArm).toBe(linux.files[2]);
    // From 0.11.0 the x86_64 packages are linked too.
    expect([linux.deb, linux.rpm, linux.pisi]).toEqual([linux.files[4], linux.files[5], linux.files[6]]);
    for (const f of linux.files)
      expect(f.url).toBe(`https://github.com/candygoogy/featherplay/releases/download/v${release.version}/${f.name}`);
    expect(linux.page).toBe(`https://github.com/candygoogy/featherplay/releases/tag/v${release.version}`);
  });
});

describe("colour helpers", () => {
  it("gives every song's lyrics panel the app's three levels: playing white, to come 4.5:1, sung 3:1", () => {
    for (const s of songs) {
      const ink = lyricInks(s.colour);
      // As the app's colour::lyric_panel: deep enough for white to keep 8:1.
      expect(contrast("#FFFFFF", ink.ground), s.title).toBeGreaterThanOrEqual(8);
      const next = contrast(ink.next, ink.ground);
      const past = contrast(ink.past, ink.ground);
      expect(next, s.title).toBeGreaterThanOrEqual(4.5);
      expect(next, s.title).toBeLessThan(5.2);
      expect(past, s.title).toBeGreaterThanOrEqual(3);
      expect(past, s.title).toBeLessThan(3.6);
      // Drawn as white at that alpha over the panel.
      for (const [css, drawn] of [[ink.nextCss, ink.next], [ink.pastCss, ink.past]]) {
        const a = Number(css.match(/^rgb\(255 255 255 \/ ([\d.]+)\)$/)![1]);
        expect(mix("#FFFFFF", ink.ground, a), s.title).toBe(drawn);
      }
      // Still the cover's colour: the usual 60 % mix when that's already deep enough.
      if (contrast("#FFFFFF", mix(s.colour, "#0F0F0F", 0.6)) >= 8) expect(ink.ground).toBe(mix(s.colour, "#0F0F0F", 0.6));
    }
  });
  it("measures contrast like WCAG", () => {
    expect(contrast("#FFFFFF", "#000000")).toBeCloseTo(21, 1);
    expect(contrast("#777777", "#FFFFFF")).toBeCloseTo(4.48, 1);
  });
  it("mixes in sRGB like color-mix()", () => {
    expect(mix("#FF0000", "#0000FF", 0.5)).toBe("#800080");
  });
});

import { downloadOptions, heroPicks, linuxPackages } from "../../src/data/release";
describe("the download's options", () => {
  const file = { name: "f", bytes: 10_485_760, sizeMB: 10, url: "https://example.org/" };
  const base = { version: "1.0.0", url: "https://example.org/", sizeMB: 10, linux: null };
  it("recommends the installer when there is one, with the exe beside it", () => {
    const o = downloadOptions({ ...base, installer: file, portable: file });
    expect(o.map((x) => [x.id, x.primary])).toEqual([
      ["installer", true],
      ["portable", false],
    ]);
  });
  it("makes the exe the one button when it's the only file", () => {
    const o = downloadOptions({ ...base, installer: null, portable: file });
    expect(o).toHaveLength(1);
    expect(o[0]).toMatchObject({ id: "portable", primary: true, action: "Download the exe" });
  });
  it("offers the per-user installer and the exe by name, with the v0.14.2 release's sizes and direct links", async () => {
    const { release, sizeLabel } = await import("../../src/data/release");
    expect(release.installer?.name).toBe(`featherplay-setup-${release.version}.exe`);
    expect(release.version).toBe("0.14.2");
    expect(release.installer?.bytes).toBe(18_017_681);
    expect(release.portable?.bytes).toBe(48_833_536);
    expect(release.installer?.url).toBe(
      "https://github.com/candygoogy/featherplay/releases/download/v0.14.2/featherplay-setup-0.14.2.exe",
    );
    expect(release.portable?.url).toBe("https://github.com/candygoogy/featherplay/releases/download/v0.14.2/featherplay.exe");
    // MB as Windows counts them (1,048,576 bytes).
    expect(release.installer && sizeLabel(release.installer)).toBe("17.18 MB");
    expect(release.portable && sizeLabel(release.portable)).toBe("46.57 MB");
    // Search engines get the first size that's known: the installer's.
    expect(release.sizeMB).toBe(17.18);
  });
  it("shows a dash for a file not measured yet", async () => {
    const { sizeLabel } = await import("../../src/data/release");
    expect(sizeLabel({ name: "f", bytes: null, sizeMB: null, url: "https://example.org/" })).toBe("\u2013");
  });
  it("the comparison's download figure is the installer's size, read from the release", async () => {
    const { release } = await import("../../src/data/release");
    expect(figures[0].downloadMB).toBe(release.installer!.sizeMB);
  });
  it("the first screen's Download: the installer on Windows, each machine's AppImage on Linux, each naming the other system", () => {
    const linux = { appImage: { ...file, name: "x64" }, appImageArm: { ...file, name: "arm" }, files: [], page: "https://example.org/", deb: null, rpm: null };
    const picks = heroPicks({ ...base, installer: { ...file, name: "setup" }, portable: file, linux });
    expect(picks.map((p) => [p.os, p.file.name, p.also])).toEqual([
      ["windows", "setup", "Linux"],
      ["linux", "x64", "Windows"],
      ["linux-arm", "arm", "Windows"],
    ]);
    // No aarch64 build: an Arm machine goes to the section; no Linux build: Windows alone.
    expect(heroPicks({ ...base, installer: null, portable: file, linux: { ...linux, appImageArm: null } }).map((p) => p.os)).toEqual(["windows", "linux"]);
    expect(heroPicks({ ...base, installer: null, portable: file })).toEqual([{ os: "windows", file, also: null }]);
  });
  it("the Linux row's packages: the .deb for Ubuntu and Debian, the .rpm for Fedora and openSUSE, then the .pisi for Pisi Linux, those the release has", () => {
    const linux = { appImage: file, appImageArm: null, files: [], page: "https://example.org/", deb: null, rpm: null };
    expect(linuxPackages(linux)).toEqual([]);
    const deb = { ...file, name: "featherplay_1.0.0_amd64.deb" };
    const rpm = { ...file, name: "featherplay-1.0.0.x86_64.rpm" };
    const pisi = { ...file, name: "featherplay-1.0.0.x86_64.pisi" };
    expect(linuxPackages({ ...linux, deb, rpm, pisi }).map((p) => [p.label, p.systems, p.file.name])).toEqual([
      [".deb", "Ubuntu and Debian", "featherplay_1.0.0_amd64.deb"],
      [".rpm", "Fedora, openSUSE", "featherplay-1.0.0.x86_64.rpm"],
      [".pisi", "Pisi Linux", "featherplay-1.0.0.x86_64.pisi"],
    ]);
    expect(linuxPackages({ ...linux, rpm }).map((p) => p.label)).toEqual([".rpm"]);
  });
  it("can offer the installer alone", () => {
    expect(downloadOptions({ ...base, installer: file, portable: null }).map((x) => x.id)).toEqual(["installer"]);
  });
});

describe("what featherplay leaves out", () => {
  it("ties Pear's entries to Chromium, Electron or video, and the groups add up", async () => {
    const { installFolders, leftOutTotals } = await import("../../src/data/numbers");
    const by = (n: string) => installFolders.pear.entries.find((e) => e.name === n)!;
    expect(by("chrome_100_percent.pak").group).toBe("chromium");
    expect(by("libGLESv2.dll").group).toBe("chromium");
    expect(by("resources").group).toBe("electron");
    expect(by("LICENSE.electron.txt").group).toBe("electron");
    expect(by("ffmpeg.dll").group).toBe("video");
    expect(by("vk_swiftshader.dll").group).toBe("video");
    expect(by("Uninstall YouTube Music.exe").group).toBeUndefined();
    const sum = (["chromium", "electron", "video"] as const).reduce((n, g) => n + leftOutTotals(g).bytes, 0);
    expect(sum + by("Uninstall YouTube Music.exe").bytes).toBe(installFolders.pear.bytes);
  });
});

describe.each(sets)("Now playing's fields (src/sets/%s/fields.css, scripts/fields.mjs)", (name, { songs }) => {
  const css = readFileSync(new URL(`../../src/sets/${name}/fields.css`, import.meta.url), "utf8");
  const rule = (id: string) => {
    const body = css.split(`[data-song="${id}"] {`)[1]?.split("}")[0] ?? "";
    return Object.fromEntries([...body.matchAll(/--(f[dl]-[a-z0-9]+): (#[0-9a-f]{6})/g)].map((m) => [m[1], m[2]]));
  };
  it("has every song's, and its lyrics' inks keep the app's floors on each band, both themes", () => {
    for (const s of songs) {
      const f = rule(s.id);
      for (const t of ["fd", "fl"]) {
        for (const band of ["top", "mid", "low"]) {
          const ground = f[`${t}-${band}`];
          expect(ground, `${s.id} ${t}-${band}`).toMatch(/^#/);
          expect(contrast(f[`${t}-ink1`], ground), `${s.id} ${t} playing on ${band}`).toBeGreaterThanOrEqual(7);
          expect(contrast(f[`${t}-ink2`], ground), `${s.id} ${t} to come on ${band}`).toBeGreaterThanOrEqual(4.5);
          expect(contrast(f[`${t}-ink3`], ground), `${s.id} ${t} sung on ${band}`).toBeGreaterThanOrEqual(3);
        }
      }
    }
  });
  it("keeps the words read on the song page's own ground, both themes", () => {
    // replica.css .stage: the light (glow) over the page's head and foot; the Up next card in
    // its Lyrics tab holds lines too.
    for (const s of songs) {
      const f = rule(s.id);
      for (const t of ["fd", "fl"])
        for (const part of ["glow", "head", "foot", "panel"]) {
          const ground = f[`${t}-${part}`];
          expect(ground, `${s.id} ${t}-${part}`).toMatch(/^#/);
          expect(contrast(f[`${t}-ink1`], ground), `${s.id} ${t} playing on ${part}`).toBeGreaterThanOrEqual(7);
          expect(contrast(f[`${t}-ink2`], ground), `${s.id} ${t} to come on ${part}`).toBeGreaterThanOrEqual(4.5);
          expect(contrast(f[`${t}-ink3`], ground), `${s.id} ${t} sung on ${part}`).toBeGreaterThanOrEqual(3);
        }
    }
  });
  it("keeps the player bar and Up next readable: words 4.5 on a row at rest, hovered, playing and both; icons 3 pressed", () => {
    // replica.css .bar and .queue: one flat colour each, on the song's page (dock, panel) and
    // over the others (bar, side). The theme's first ink and --g-ink2 (the second, in dark
    // halfway to the first); --tone, --f-hover and --f-pressed over them.
    const themes = {
      fd: { first: "#ffffff", over: "#ffffff", tone: 0x1a / 255, hover: 0x1f / 255, press: 0x33 / 255 },
      fl: { first: "#0f0f0f", over: "#000000", tone: 0x0f / 255, hover: 0x12 / 255, press: 0x2b / 255 },
    };
    for (const s of songs) {
      const f = rule(s.id);
      for (const [t, { first, over, tone, hover, press }] of Object.entries(themes)) {
        const second = t === "fd" ? mix(f["fd-ink2"], f["fd-ink1"], 0.5) : f["fl-ink2"];
        for (const part of ["dock", "panel", "bar", "side"]) {
          const ground = f[`${t}-${part}`];
          expect(ground, `${s.id} ${t}-${part}`).toMatch(/^#/);
          const row = mix(over, ground, tone);
          // The seek line's track: 48 % of the first ink.
          expect(contrast(mix(first, ground, 0.48), ground), `${s.id} ${t} track on ${part}`).toBeGreaterThanOrEqual(3);
          for (const ink of [first, second]) {
            for (const under of [ground, mix(over, ground, hover), row, mix(over, row, hover)])
              expect(contrast(ink, under), `${s.id} ${t} ${ink} on ${part} (${under})`).toBeGreaterThanOrEqual(4.5);
            expect(contrast(ink, mix(over, ground, press)), `${s.id} ${t} ${ink} on ${part}, pressed`).toBeGreaterThanOrEqual(3);
          }
        }
      }
    }
  });
  it("keeps Home's card readable from the art's edge to its end, a hovered row of what comes next too", () => {
    // replica.css .band: from --f?-lead to --f?-tail. The first ink, and the second at 75 % of
    // white or 70 % of black. (--f?-band, the phone's own card, holds the same.)
    const themes = [
      ["fd", "#ffffff", "#ffffff", 0xbf / 255, 0x17 / 255],
      ["fl", "", "#000000", 0xb3 / 255, 0x12 / 255],
    ] as const;
    for (const s of songs) {
      const f = rule(s.id);
      for (const [t, first, second, alpha, hover] of themes)
        for (const part of ["lead", "tail", "band"]) {
          const ground = f[`${t}-${part}`];
          expect(ground, `${s.id} ${t}-${part}`).toMatch(/^#/);
          expect(contrast(first || f["fl-ink1"], ground), `${s.id} ${t} ${part}`).toBeGreaterThanOrEqual(7);
          for (const under of [ground, mix(second, ground, hover)])
            expect(contrast(mix(second, under, alpha), under), `${s.id} ${t} ${part}, second ink on ${under}`).toBeGreaterThanOrEqual(4.5);
        }
    }
  });
});
