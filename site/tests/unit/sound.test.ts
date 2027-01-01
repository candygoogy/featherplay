import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPlayer, lineNow, moving, SOUND_DRIFT_MS, type Heard } from "../../src/demo/player";
import { bindAudio, WAIT_MS, type AudioLike } from "../../src/demo/audio";
import { set as free } from "../../src/sets/free/songs";

// The demo's sound: the free set's songs (src/demo/audio.ts) and the clock that keeps to them
// (player.ts followSound).

function frames(visible = () => true) {
  return {
    now: () => Date.now(),
    raf: (cb: (t: number) => void) => setTimeout(() => cb(Date.now()), 16) as unknown as number,
    caf: (id: number) => clearTimeout(id),
    visible,
  };
}

const songs = free.songs;
const withLyrics = songs.find((s) => s.lyrics.length > 0)!;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-18T21:00:00Z"));
});
afterEach(() => vi.useRealTimers());

describe("the clock keeps to the sound", () => {
  it("follows the clip's place while it sounds, and runs alone when it says nothing", () => {
    const p = createPlayer(songs, frames());
    let heard: Heard = null;
    p.followSound(() => heard);
    p.play(withLyrics.id);
    // Nothing said yet: the clock runs on its own.
    vi.advanceTimersByTime(1500);
    expect(p.state.positionMs).toBeGreaterThan(1400);
    // The clip is somewhere else (it started late): the clock goes back to it.
    heard = 200;
    vi.advanceTimersByTime(20);
    expect(p.state.positionMs).toBeLessThan(200 + SOUND_DRIFT_MS);
    // Small differences (two clocks read a step apart) are left alone.
    heard = p.state.positionMs + SOUND_DRIFT_MS / 2;
    const before = p.state.positionMs;
    vi.advanceTimersByTime(16);
    expect(p.state.positionMs - before).toBeLessThan(40);
    heard = null;
    const at = p.state.positionMs;
    vi.advanceTimersByTime(1000);
    expect(p.state.positionMs).toBeGreaterThan(at + 900);
    // Following the sound is no jump (the clip isn't sent back to itself), but it's counted.
    expect(p.state.jumps).toBe(1);
    expect(p.state.retimes).toBe(1);
  });

  it("waits while the clip loads, the lines and progress holding with it, then runs on from there", () => {
    const p = createPlayer(songs, { ...frames(), initial: { songId: withLyrics.id, positionMs: 20_000 } });
    let heard: Heard = "wait";
    p.followSound(() => heard);
    p.resume();
    vi.advanceTimersByTime(1000);
    expect(p.state.waiting).toBe(true);
    expect(moving(p.state)).toBe(false);
    expect(p.state.positionMs).toBeLessThan(20_100);
    const line = lineNow(p.state);
    // It sounds: the clock runs on from where it held, with the clip.
    heard = 20_000;
    vi.advanceTimersByTime(20);
    expect(p.state.waiting).toBe(false);
    expect(moving(p.state)).toBe(true);
    heard = null;
    vi.advanceTimersByTime(500);
    expect(p.state.positionMs).toBeGreaterThan(20_400);
    expect(p.state.positionMs).toBeLessThan(20_700);
    expect(lineNow(p.state)).toBeGreaterThanOrEqual(line);
    // A pause while waiting ends the wait.
    heard = "wait";
    vi.advanceTimersByTime(50);
    p.pause();
    expect(p.state.waiting).toBe(false);
  });

  it("ends the song where the clip ran out, and goes on to the next", () => {
    const p = createPlayer(songs, frames());
    let heard: Heard = null;
    p.followSound(() => heard);
    p.play(songs[0].id);
    vi.advanceTimersByTime(500);
    heard = "ended";
    vi.advanceTimersByTime(20);
    expect(p.state.song?.id).toBe(songs[1].id);
    expect(p.state.positionMs).toBeLessThan(100);
  });
});

/** An audio element's slice, as a test can drive it. */
class FakeAudio {
  src = "";
  playbackRate = 1;
  preservesPitch = true;
  volume = 1;
  muted = false;
  paused = true;
  seeking = false;
  ended = false;
  readyState = 0;
  error: MediaError | null = null;
  preload = "";
  plays = 0;
  seeks = 0;
  refuse = false;
  #time = 0;
  #events: Record<string, (() => void)[]> = {};
  get currentTime() {
    return this.#time;
  }
  set currentTime(t: number) {
    this.#time = t;
    this.seeks++;
  }
  canPlayType(type: string) {
    return type.includes("opus") ? "probably" : "";
  }
  play() {
    this.plays++;
    if (this.refuse) return Promise.reject(new DOMException("blocked", "NotAllowedError"));
    this.paused = false;
    return Promise.resolve();
  }
  pause() {
    this.paused = true;
  }
  addEventListener(type: string, fn: () => void) {
    (this.#events[type] ??= []).push(fn);
  }
  /** Loaded and sounding at `t` seconds. */
  sounding(t: number) {
    this.readyState = 4;
    this.#time = t;
  }
}

function setup(options: { hidden?: () => boolean; refuse?: boolean } = {}) {
  const p = createPlayer(songs, { ...frames(), initial: { songId: songs[0].id, positionMs: free.startMs } });
  const made: FakeAudio[] = [];
  const binding = bindAudio(p, {
    create: () => {
      const a = new FakeAudio();
      a.refuse = !!options.refuse;
      made.push(a);
      return a as unknown as AudioLike;
    },
    now: () => Date.now(),
    hidden: options.hidden ?? (() => false),
  })!;
  return { p, made, binding };
}

describe("the sound (src/demo/audio.ts)", () => {
  it("changing speed keeps the sound and lyrics together without seeking or skipping a wait", () => {
    const { p, made } = setup();
    p.resume();
    const a = made[0];
    const seeks = a.seeks;
    vi.advanceTimersByTime(100);
    p.setSpeed(1.37, true);
    expect(p.state.waiting).toBe(true);
    expect(a.playbackRate).toBe(1.37);
    expect(a.preservesPitch).toBe(false);
    p.followSound(() => null);
    vi.advanceTimersByTime(16);
    const from = p.state.positionMs;
    vi.advanceTimersByTime(500);
    p.setSpeed(0.5, false);
    vi.advanceTimersByTime(500);
    p.pause();
    expect(p.state.positionMs - from).toBeCloseTo(935);
    expect(a.seeks).toBe(seeks);
  });

  it("nothing is made before play; play loads the song's Opus clip at the clock's place", () => {
    const { p, made } = setup();
    p.seek(30_000);
    p.toggleMute();
    p.toggleMute();
    expect(made).toHaveLength(0);
    p.resume();
    expect(made).toHaveLength(1);
    const a = made[0];
    expect(a.src).toBe(songs[0].clip!.opus);
    expect(a.currentTime).toBe(30);
    expect(a.plays).toBe(1);
    expect(a.volume).toBeCloseTo(0.49);
  });

  it("uses M4A when the browser confidently supports both formats and probes only on first play", () => {
    const p = createPlayer(songs, { ...frames(), initial: { songId: songs[0].id, positionMs: free.startMs } });
    const audio = new FakeAudio();
    let probes = 0;
    audio.canPlayType = () => { probes++; return "probably"; };
    bindAudio(p, { create: () => audio as unknown as AudioLike });
    p.resume();
    expect(audio.src).toBe(songs[0].clip!.m4a);
    const calls = probes;
    p.seek(30_000);
    p.play(songs[1].id);
    expect(audio.src).toBe(songs[1].clip!.m4a);
    expect(probes).toBe(calls);
  });

  it("moves the clip only on a jump, never on the clock's ticks; another song loads its own clip", async () => {
    const { p, made } = setup();
    p.resume();
    const a = made[0];
    a.sounding(free.startMs / 1000);
    const seeks = a.seeks;
    vi.advanceTimersByTime(1500);
    expect(a.seeks).toBe(seeks);
    p.seek(40_000);
    expect(a.seeks).toBe(seeks + 1);
    expect(a.currentTime).toBe(40);
    p.next();
    expect(a.src).toBe(songs[1].clip!.opus);
    expect(a.currentTime).toBe(0);
    expect(made).toHaveLength(1);
  });

  it("tells the clock to wait while the clip loads, then its place; pause and mute follow the store", () => {
    const { p, made, binding } = setup();
    p.resume();
    const a = made[0];
    expect(binding.heard()).toBe("wait");
    a.sounding(21.5);
    expect(binding.heard()).toBe(21_500);
    p.toggleMute();
    expect(a.muted).toBe(true);
    expect(a.volume).toBe(0);
    p.toggleMute();
    p.pause();
    expect(a.paused).toBe(true);
    expect(binding.heard()).toBeNull();
  });

  it("keeps waiting on a clip that stalls, the clock never running ahead of it, and asks it again", () => {
    const { p, made, binding } = setup();
    p.resume();
    const a = made[0];
    // The network dropped the first play(): the element sits paused, with nothing loaded.
    a.paused = true;
    expect(binding.heard()).toBe("wait");
    vi.advanceTimersByTime(WAIT_MS * 3);
    expect(binding.heard()).toBe("wait");
    expect(p.state.waiting).toBe(true);
    expect(p.state.positionMs).toBeLessThan(free.startMs + 100);
    expect(a.plays).toBeGreaterThan(1);
    // Only a clip that fails lets the clock run on its own.
    a.error = { code: 2 } as MediaError;
    expect(binding.heard()).toBeNull();
  });

  it("when the browser refuses to start it, the demo goes on muted and doesn't retry each frame", async () => {
    const { p, made, binding } = setup({ refuse: true });
    p.resume();
    await vi.advanceTimersByTimeAsync(800);
    expect(p.state.muted).toBe(true);
    expect(p.state.playing).toBe(true);
    expect(made[0].plays).toBe(1);
    expect(binding.heard()).toBeNull();
    // Sound pressed (a gesture): it tries again.
    p.toggleMute();
    expect(made[0].plays).toBe(2);
  });

  it("a hidden tab stops the sound with the clock; shown again, both go on from the clock's place", () => {
    let hidden = false;
    const { p, made, binding } = setup({ hidden: () => hidden });
    p.resume();
    const a = made[0];
    a.sounding(21);
    hidden = true;
    binding.render(p.state);
    expect(a.paused).toBe(true);
    hidden = false;
    binding.render(p.state);
    expect(a.paused).toBe(false);
    expect(a.currentTime).toBeCloseTo(p.state.positionMs / 1000, 1);
  });
});
